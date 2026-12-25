# Synced and saved data

Java: `com.lowdragmc.lowdraglib2.syncdata`. Rust: [`crates/ldlib2/src/syncdata`](../crates/ldlib2/src/syncdata/mod.rs).

Keeps an object the same on a server and its clients, and in a save. Java finds the fields by reflection over
annotations. **Rust has no reflection, so each field is declared**: a name, a closure that reads it, one that writes it,
and what the annotations would say.

- [The pieces](#the-pieces) · [A block entity](#a-block-entity) · [Annotations](#annotations)
- [What types can be in a field](#what-types-can-be-in-a-field) · [How a change is noticed](#how-a-change-is-noticed)
- [Saving: PersistedParser](#saving-persistedparser) · [Undo and "is it saved"](#undo-and-is-it-saved)
- [RPC](#rpc) · [Sending many updates](#sending-many-updates) · [Rules that will bite](#rules-that-will-bite) · [What is not here](#what-is-not-here)

For the values of a UI, see [ui.md](ui.md#values-between-two-sides). They have their own sync.

## The pieces

| Rust | Java | What it is |
|---|---|---|
| [`ManagedKey<T, H>`](../crates/ldlib2/src/syncdata/field.rs) | `ManagedKey`, a field with its annotations | One field of every `H` |
| `ManagedObjectKey<H>` | a field whose type is `IManaged` | A field that has managed fields itself |
| `FieldHolder<H>` | `ManagedFieldHolder` | All keys and RPC methods of a type, made once |
| [`Ref`](../crates/ldlib2/src/syncdata/ref_impl.rs) | `IRef` | One field of one object: is it dirty? |
| [`FieldManagedStorage`](../crates/ldlib2/src/syncdata/storage.rs), `MultiManagedStorage` | same | The refs of one object, or of several |
| [`SyncHolder`, `PersistManagedHolder`, `RpcManagedHolder`](../crates/ldlib2/src/syncdata/holder.rs) | `ISyncMangedHolder`, `IPersistManagedHolder`, `IRPCManagedHolder` | Send, save, call |
| [`BlockEntityHolder<S>`](../crates/ldlib2/src/syncdata/block_entity.rs) | `ISyncPersistRPCBlockEntity` | All three, for a block |
| `Subscription` | `ISubscription` | Undoes a registration. Dropping it does nothing |

There is no `IManaged` to implement. The object is `Rc<RefCell<H>>`, and its storage is kept **next to** it.

## A block entity

```rust
use std::cell::RefCell;
use std::rc::Rc;

use glam::IVec3;
use ldlib2::syncdata::{
    Accessor, BlockEntityHolder, FieldHolder, ManagedKey, PersistManagedHolder, Reader, SyncHolder,
    SyncUpdate, Writer,
};

#[derive(Default)]
struct Furnace {
    energy: i32,
    owner: Option<String>,
}

type Shared = Rc<RefCell<Furnace>>;

/// `ManagedFieldHolder`: once per type.
fn fields() -> FieldHolder<Furnace> {
    let mut fields = FieldHolder::new("Furnace");
    fields.push(Rc::new(
        // @Persisted @DescSynced private int energy;
        ManagedKey::new(
            "energy",
            |own: &Shared| own.borrow().energy,
            Some(|own: &Shared, energy| own.borrow_mut().energy = energy),
            Accessor::unique(),
        )
        .persisted()
        .dest_sync()
        .on_update(|_, old, new| println!("energy: {old} -> {new}")), // @UpdateListener
    ));
    fields.push(Rc::new(
        ManagedKey::new(
            "owner",
            |own: &Shared| own.borrow().owner.clone(),
            Some(|own: &Shared, owner| own.borrow_mut().owner = owner),
            Accessor::unique(),
        )
        .persisted(),
    ));
    fields
}

fn place(fields: &FieldHolder<Furnace>) -> BlockEntityHolder<Furnace> {
    let state = Rc::new(RefCell::new(Furnace::default()));
    let set_changed = || { /* BlockEntity.setChanged() */ };
    let render_update = || { /* @RequireRerender fields call this */ };
    BlockEntityHolder::new(state, fields, IVec3::new(1, 2, 3), set_changed, render_update)
}

let fields = fields();
let (server, client) = (place(&fields), place(&fields));

// The chunk is sent: everything that is synced.
assert!(client.deserialize_initial_data(&server.serialize_initial_data()));

// A tick later: only what changed, as bytes.
server.state().borrow_mut().energy = 40;
let update = server.sync(false).expect("something changed");
let mut writer = Writer::new();
update.write(&mut writer);
let received = SyncUpdate::read(&mut Reader::new(writer.as_bytes())).unwrap();
assert!(client.handle_sync_packet(&received));
assert_eq!(client.state().borrow().energy, 40);
assert!(server.sync(false).is_none(), "and nothing after that");

// `saveAdditional` and `loadAdditional`.
let mut tag = serde_json::Map::new();
server.save_managed_persistent_data(&mut tag, false);
let loaded = place(&fields);
assert!(loaded.load_managed_persistent_data(&tag));
assert_eq!(loaded.state().borrow().energy, 40);
```

What the host does. **There is no network and no block entity in this crate**, so nothing is sent for you:

| When | Call |
|---|---|
| Every tick, on the server | `sync(false)`, or `SyncPacketBatch::sync`, for each holder |
| A client sees the chunk | `serialize_initial_data` there, `deserialize_initial_data` here |
| An update arrives | `handle_sync_packet` |
| Save, load, drop | `save_managed_persistent_data(tag, for_drop)`, `load_managed_persistent_data` |
| `set_changed` is called | mark the chunk as unsaved |

For custom data next to the fields, implement `SyncHolder` and `PersistManagedHolder` on a type of your own and
override `write_custom_sync_data`/`read_custom_sync_data` or `save_custom_persisted_data`/`load_custom_persisted_data`.

## Annotations

| Java | Rust |
|---|---|
| `@DescSynced` | `ManagedKey::dest_sync()` |
| `@Persisted`, `@Persisted(key = "x")` | `.persisted()`, `.persistent_key("x")` |
| `@DropSaved` | `.drop_saved()` |
| `@LazyManaged` | `.lazy()`. Then `storage.mark_dirty("name")` is the only thing that makes it dirty |
| `@RequireRerender` | `.require_rerender()` |
| `@ConditionalSynced(methodName = …)` | `.conditional_synced(\|own, value\| ..)`. A change waits while it is false |
| `@UpdateListener(methodName = …)` | `.on_update(\|own, old, new\| ..)` |
| `@ReadOnlyManaged` | `.read_only_managed(ReadOnlyManaged::new(uid, create))`, `.on_dirty(..)` |
| `@RPCMethod` | `FieldHolder::push_rpc(RpcMethod)`: see [RPC](#rpc) |
| `@ManagedCodec` | the key's own two closures: read and write another type than the field has |
| `@SkipPersistedValue` | `PersistedParser::skip` |
| `subPersisted`, `subFlattenPersisted` | `SubField`, `SubField::flat` |

The superclass's fields are `FieldHolder::merge(parent)`.

A wrong method name in an annotation fails at runtime in Java. Here it does not compile. What still can go wrong is a
field you forgot to declare: **it is silently neither synced nor saved.**

## What types can be in a field

Any `T: Clone + Serialize + DeserializeOwned`. There is no accessor to register first. A field that may be null is an
`Option`.

| Field | Notes |
|---|---|
| Numbers, text, enums, structs, tuples, `Vec`, `HashSet`, glam vectors, `Uuid` | derive serde and use them |
| `HashMap<K, V>` | `K` has to be a text or an integer. With any other key, such as a tuple or a position, the whole map is encoded as **null, and neither saved nor synced**. Declare a `Vec<(K, V)>` for those |
| Items, fluids, block states | the plain values in [`utils/data.rs`](../crates/ldlib2/src/utils/data.rs) and [`utils/xml.rs`](../crates/ldlib2/src/utils/xml.rs): an id, not a registry entry |
| `f32` and `f64` infinity | written as the largest `f64` with its sign, and infinite again as an `f32` |
| `NaN` | written as null, so it does not come back |

A list or map with one entry that cannot be read loses that entry and keeps the rest.

[`AccessorRegistries`](../crates/ldlib2/src/syncdata/accessor.rs) still exists, for a field whose type is only known as
a `TypeDesc`. A `ManagedKey` does not need it. Java's `Ingredient`, `FluidIngredient` and `RecipeHolder` have no type
here.

### Saved or sent in another form

`@ManagedCodec` is a key whose closures convert:

```rust
use std::cell::RefCell;
use std::rc::Rc;

use ldlib2::syncdata::{Accessor, DynManagedKey, ManagedKey};
use serde_json::json;

struct Beam {
    color: i32,
}

type Shared = Rc<RefCell<Beam>>;

let color = ManagedKey::new(
    "color",
    |own: &Shared| format!("{:08x}", own.borrow().color),
    Some(|own: &Shared, hex: String| {
        if let Ok(color) = u32::from_str_radix(&hex, 16) {
            own.borrow_mut().color = color as i32;
        }
    }),
    Accessor::unique(),
)
.persisted();
let beam = Rc::new(RefCell::new(Beam { color: -1 }));
assert_eq!(color.get_value(&beam), json!("ffffffff"));
```

## How a change is noticed

Nothing is told when a field is set. At each sync a ref compares the field with a *mark* of what it was.

| `Accessor` | Compares | Java |
|---|---|---|
| `Accessor::unique()` | what would be saved. Right for nearly everything | `codecMark` |
| `Accessor::marked(Rc::new(ContentVersionMark))` | one number, for a large value that counts its changes: `ContentVersion` | `ContentVersionStrategy` |
| `Accessor::marked(Rc::new(ClosureMark::new(mark, is_same)))` | what two closures say | `customMark` |

`unique` encodes the value in every sync. For a big one, count versions or use `.lazy()`.

## Saving: PersistedParser

For an object that is saved and not synced. [`utils/persisted_parser.rs`](../crates/ldlib2/src/utils/persisted_parser.rs).

> Data nobody else holds needs none of this. Derive `Serialize` and `Deserialize`.

```rust
use std::cell::RefCell;
use std::rc::Rc;

use ldlib2::syncdata::{Accessor, FieldHolder, ManagedKey, PersistedSerializable};
use ldlib2::utils::persisted_parser::PersistedParser;
use serde_json::json;

#[derive(Default)]
struct Lamp {
    level: i32,
}

type Shared = Rc<RefCell<Lamp>>;

let mut fields = FieldHolder::new("Lamp");
fields.push(Rc::new(
    ManagedKey::new(
        "level",
        |own: &Shared| own.borrow().level,
        Some(|own: &Shared, level| own.borrow_mut().level = level),
        Accessor::unique(),
    )
    .persisted(),
));
let parser = Rc::new(
    PersistedParser::new()
        .fields(&fields)
        .skip("level", |own: &Shared| own.borrow().level == 0) // @SkipPersistedValue
        .before_load(|own: &Shared| *own.borrow_mut() = Lamp::default()),
);

let lamp = Rc::new(RefCell::new(Lamp { level: 7 }));
let saved = parser.bind(&lamp).to_value(); // serializeNBT
assert_eq!(saved, json!({ "level": 7 }));

lamp.borrow_mut().level = 1;
parser.bind(&lamp).load_value(&saved); // deserializeNBT
assert_eq!(lamp.borrow().level, 7);

let fresh = parser.decode(Lamp::default, &saved).unwrap(); // createCodec(creator).decode
assert_eq!(fresh.borrow().level, 7);
```

- **A key that is missing leaves the field as it was.** With `skip`, reset the object in `before_load`, as above, or a
  load into a used object keeps old values.
- A value of the wrong type leaves its field alone. Java throws for some, with the fields before it already loaded.
- `beforeSerialize`, `afterSerialize` and `HolderLookup.Provider` are gone.

## Undo and "is it saved"

[`syncdata/persisted.rs`](../crates/ldlib2/src/syncdata/persisted.rs). `PersistedSerializable::to_value` is a whole
state. Put states on a [`HistoryStack`](utils.md#history) for undo. A `SavePoint` remembers the one that is in the file,
which neither the stack nor the object can know.

## RPC

Three kinds, for three places:

| You want to call | Use | Java |
|---|---|---|
| a method of a block or other holder | `RpcMethod` in the `FieldHolder`, `encode_rpc`, `handle_rpc_packet` | `@RPCMethod` |
| a function that belongs to nobody | `RpcPackets` in [`networking.rs`](../crates/ldlib2/src/networking.rs) | `@RPCPacket`, `RPCPacketDistributor` |
| something in an open UI | `RpcEvent`: see [ui.md](ui.md#values-between-two-sides) | `RPCEventBuilder` |

```rust
use std::cell::RefCell;
use std::rc::Rc;

use glam::IVec3;
use ldlib2::networking::RpcPackets;
use ldlib2::syncdata::{
    BlockEntityHolder, FieldHolder, RpcArgMeta, RpcManagedHolder, RpcMethod, RpcMethodMeta,
    RpcSender, TypeDesc,
};
use serde_json::json;
use uuid::Uuid;

// A method of a block.
let mut fields = FieldHolder::<i32>::new("Dial");
let level = RpcArgMeta { name: "level".into(), ty: TypeDesc::Named("Int") };
fields.push_rpc(RpcMethod::new(
    RpcMethodMeta::new("setLevel", vec![level]),
    |own: &Rc<RefCell<i32>>, sender: &RpcSender, args| {
        // The type is only documentation. Check what a client sent.
        if let (true, Some(level @ 0..=15)) = (sender.player().is_some(), args[0].as_i64()) {
            *own.borrow_mut() = level as i32;
        }
    },
));
let make = || {
    let state = Rc::new(RefCell::new(0));
    BlockEntityHolder::new(state, &fields, IVec3::ZERO, || {}, || {})
};
let (server, client) = (make(), make());
let from = RpcSender::Client { player: Uuid::from_u128(1) };

// 0 is the first object of the holder. Only a `MultiManagedStorage` has more.
let bytes = client.encode_rpc(0, "setLevel", &[json!(9)]).unwrap(); // rpcToServer
server.handle_rpc_packet(&from, &bytes).unwrap();
let refused = client.encode_rpc(0, "setLevel", &[json!(99)]).unwrap();
server.handle_rpc_packet(&from, &refused).unwrap();
assert_eq!(*server.state().borrow(), 9);

// A function by name, on both sides under the same one.
let mut packets = RpcPackets::default();
assert!(packets.register("mymod:ping", 1, |_, args| println!("{}", args[0])));
let call = packets.call("mymod:ping", &[json!("hello")]).unwrap();
packets.receive(RpcSender::Server, &call).unwrap();
```

`rpcToServer`, `rpcToPlayer`, `rpcToTracking` and `rpcToAllPlayers` are gone: they are four ways to send the bytes, and
the host's. Put the block's position in front of them yourself.

## Sending many updates

`SyncPacketBatch<K>` gathers the updates of a tick by chunk, leaves out chunks nobody watches, and packs the rest into
packets of at most 256 KiB:

```rust
use std::cell::RefCell;
use std::rc::Rc;

use glam::IVec3;
use ldlib2::syncdata::{
    Accessor, BlockEntityHolder, FieldHolder, ManagedKey, SyncPacketBatch,
};

let mut fields = FieldHolder::<i32>::new("Counter");
fields.push(Rc::new(
    ManagedKey::new(
        "count",
        |own: &Rc<RefCell<i32>>| *own.borrow(),
        Some(|own: &Rc<RefCell<i32>>, count| *own.borrow_mut() = count),
        Accessor::unique(),
    )
    .dest_sync(),
));
let state = Rc::new(RefCell::new(0));
let block = BlockEntityHolder::new(state, &fields, IVec3::new(17, 0, 0), || {}, || {});
let mut batch = SyncPacketBatch::new();

*block.state().borrow_mut() = 1;
batch.sync(&block, block.pos(), block.tracking_pos(), false);
let mut sent = Vec::new();
batch.send(|_chunk| true, |chunk, packets| sent.push((chunk, packets.len())));
assert_eq!(sent, [((1, 0), 1)]);
```

## Rules that will bite

| Rule | Why |
|---|---|
| Do not call into a holder while you have its state borrowed | The closures of a key borrow it. A second `borrow_mut` panics |
| Do not keep the storage inside the object | A ref holds the object, so neither would ever be freed |
| Declare the same fields in the same order on both sides | An update names a field by its position |
| Keep it on one thread | Everything is `Rc`. Java's `useAsyncThread` is gone. See [`async.rs`](utils.md#async) for work that can move |
| Look at what is returned | Where Java throws or logs, you get `false`, `None` or an `RpcError` |
| Saves Java wrote are not read | They are binary NBT. This is JSON |

## What is not here

| Java | Instead |
|---|---|
| `IAccessor` and its classes, `TypeFabricator`, `StackSnapshots` | serde |
| `DynamicOps`, `Codec`, `StreamCodec` | one form, `serde_json::Value`, and [`wire`](../crates/ldlib2/src/syncdata/wire.rs) for its bytes |
| Asking who tracks a chunk, sending packets, mixins into `BlockEntity` | the host |
| `ReentrantLock`, `volatile`, `requireInit` | nothing. There is one thread |

The tests that were left out, and the bug each would catch, are listed in
[`tests/syncdata/main.rs`](../crates/ldlib2/tests/syncdata/main.rs).
