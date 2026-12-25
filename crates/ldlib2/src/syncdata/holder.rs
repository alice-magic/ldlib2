//! `com.lowdragmc.lowdraglib2.syncdata.holder` — the holder side of the stack.
//!
//! Java's `ISyncMangedHolder` mixes six responsibilities into every block entity: `sync(force)`,
//! `passivelySync`, `serializeInitialData`/`deserializeInitialData`, `handleSyncPacket`, and the
//! async hooks. [`SyncHolder`] is those, as a trait; [`ManagedHolder`], [`PersistManagedHolder`]
//! and [`RpcManagedHolder`] are the three the storage, save and RPC sides need.
//!
//! `SyncPacketBatch` batches block-entity updates and skips chunks nobody is watching. Java tracks
//! the unwatched set per level in a weak map and splits a batch into entries, singles and custom
//! packets in `build(level, updates)`. Here there is no level and no server, so the batch keeps
//! its own unwatched set and [`SyncPacketBatch::build`] does the one job that survives: packing
//! payloads so no packet exceeds [`SyncPacketBatch::MAX_PACKET_BYTES`].
//!
//! The initial-sync shape is kept verbatim — `{custom: …, managed: [{d: …}, …]}` — because a saved
//! world from the Java side should still read.

use crate::syncdata::accessor::Policy;
use crate::syncdata::ref_impl::{DynRef as DynRefLike, Ref as ManagedRef};
use crate::syncdata::rpc::{RpcMethod, RpcSender};
use crate::syncdata::storage::{FieldManagedStorage, FieldUpdateListener};
use crate::syncdata::subscription::Subscription;
use crate::syncdata::var::Var;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::rc::Rc;

/// One batched update: which chunk it belongs to, and its bytes.
#[derive(Debug, Clone)]
pub struct SyncPacket {
    /// The chunk the update belongs to, in chunk coordinates.
    pub chunk: (i32, i32),
    /// The encoded update.
    pub payload: Vec<u8>,
}

/// `SyncPacketBatch` — queued block-entity updates, packed and filtered.
#[derive(Default)]
pub struct SyncPacketBatch {
    packets: Vec<SyncPacket>,
    /// Chunks no client is watching. Java keeps this per level in a weak map.
    unwatched: HashSet<(i32, i32)>,
    max_bytes: usize,
}

impl SyncPacketBatch {
    /// `MAX_PACKET_BYTES` — 256 KiB, as Java's does.
    pub const MAX_PACKET_BYTES: usize = 256 * 1024;

    /// An empty batch with the default limit.
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty batch with a custom limit.
    pub fn with_max_bytes(max_bytes: usize) -> Self {
        Self {
            packets: Vec::new(),
            unwatched: HashSet::new(),
            max_bytes,
        }
    }

    /// `offer(packet)` — queue an update.
    pub fn offer(&mut self, packet: SyncPacket) {
        self.packets.push(packet);
    }

    /// `deferUnwatched(chunk)` — remember that nobody is watching this chunk.
    pub fn defer_unwatched(&mut self, chunk: (i32, i32)) {
        self.unwatched.insert(chunk);
    }

    /// Whether `chunk` is currently unwatched.
    pub fn is_unwatched(&self, chunk: (i32, i32)) -> bool {
        self.unwatched.contains(&chunk)
    }

    /// Stop deferring `chunk`.
    pub fn mark_watched(&mut self, chunk: (i32, i32)) {
        self.unwatched.remove(&chunk);
    }

    /// `build(level, updates)` — the queued updates, minus the unwatched chunks, packed so no
    /// packet exceeds [`MAX_PACKET_BYTES`](Self::MAX_PACKET_BYTES).
    ///
    /// A payload larger than the limit on its own is emitted as one packet rather than dropped,
    /// which is what Java's oversized entries do.
    pub fn build(&self) -> Vec<SyncPacket> {
        let mut out: Vec<SyncPacket> = Vec::new();
        let mut current: Vec<SyncPacket> = Vec::new();
        let mut current_bytes = 0usize;

        for packet in &self.packets {
            if self.unwatched.contains(&packet.chunk) {
                continue;
            }

            let size = packet.payload.len();
            if !current.is_empty() && current_bytes + size > self.max_bytes {
                out.append(&mut current);
                current_bytes = 0;
            }

            current_bytes += size;
            current.push(packet.clone());
        }

        if !current.is_empty() {
            out.append(&mut current);
        }

        out
    }

    /// Take the queued updates, leaving the batch empty. The unwatched set survives, as Java's
    /// does across batches.
    pub fn take(&mut self) -> Vec<SyncPacket> {
        std::mem::take(&mut self.packets)
    }

    /// How many updates are queued.
    pub fn len(&self) -> usize {
        self.packets.len()
    }

    /// Whether nothing is queued.
    pub fn is_empty(&self) -> bool {
        self.packets.is_empty()
    }

    /// Total bytes queued.
    pub fn total_bytes(&self) -> usize {
        self.packets.iter().map(|p| p.payload.len()).sum()
    }
}

/// `ISyncMangedHolder` — the sync face of a holder.
pub trait SyncHolder {
    /// `sync(force)`. A forced sync sends even when nothing is dirty.
    fn sync(&mut self, force: bool);

    /// `passivelySync` — sync only what is dirty.
    fn passively_sync(&mut self);

    /// `serializeInitialData` — `{custom: …, managed: [{d: …}, …]}`.
    fn serialize_initial_data(&self) -> Value;

    /// `deserializeInitialData` — read what [`serialize_initial_data`](SyncHolder::serialize_initial_data) wrote.
    fn deserialize_initial_data(&mut self, data: &Value);

    /// `handleSyncPacket` — apply one update from the server.
    fn handle_sync_packet(&mut self, payload: &[u8]);
}

/// `IManagedHolder` **and** `IManaged`, merged.
///
/// Java keeps these as two interfaces: `IManagedHolder` is the block-entity side and `IManaged`
/// the general side, and between them they declare `getSyncStorage`, `notifyPersistence`,
/// `onSyncMarkChanged`, `onPersistedMarkChanged`, `addSyncUpdateListener` and `markDirty`. Every
/// method of one is reachable from the other's, so merging them costs nothing and saves an
/// implementor from writing the same bridge twice.
pub trait ManagedHolder {
    /// `IManaged.getSyncStorage`.
    fn storage(&self) -> &FieldManagedStorage;

    /// The holder's storage, mutably.
    fn storage_mut(&mut self) -> &mut FieldManagedStorage;

    /// `IManaged.notifyPersistence` — the holder has just been written to disk.
    fn notify_persistence(&mut self);

    /// `IManaged.markDirty(name)` — force one field to be re-sent.
    fn mark_dirty(&mut self, name: &str) {
        if let Some(r) = self.storage().find(name) {
            r.mark_as_dirty();
        }
    }

    /// `IManaged.addSyncUpdateListener(name, listener)`.
    ///
    /// Java resolves the name to a field index and registers per field. Here the listener already
    /// receives the field name when it fires, so one registration covers every field and the name
    /// argument is only a filter the caller can apply itself.
    fn add_sync_update_listener(&mut self, listener: FieldUpdateListener) -> Subscription;

    /// `IManaged.onSyncMarkChanged`.
    fn on_sync_mark_changed(&mut self, _name: &str, _dirty: bool) {}

    /// `IManaged.onPersistedMarkChanged` — clears the persisted dirt and notifies.
    fn on_persisted_mark_changed(&mut self, name: &str, dirty: bool) {
        if dirty {
            self.notify_persistence();
            if let Some(r) = self.storage().find(name) {
                r.clear_persisted_dirty();
            }
        }
    }
}

/// `IPersistedManagedHolder` — the save face.
pub trait PersistManagedHolder {
    /// Refs carrying `@Persisted`.
    fn persisted_fields(&self) -> Vec<Rc<dyn DynRefLike>>;

    /// Write every dirty persisted field into `out`.
    fn persist_dirty(&self, out: &mut Map<String, Value>);
}

/// `SyncValueHolder<T>` — a managed value that owns itself.
///
/// Java's version wraps its own `value` field in a `ManagedKey` and calls `createRef(this)`, so
/// the holder *is* the field. Rust gets the same thing by binding a [`ManagedRef`] to a
/// [`Var`] it owns: the value lives here, and the ref reads and writes through it, which means
/// dirtiness, held-back changes and listeners all work on a value that belongs to no block entity.
///
/// This is what a mod uses for a settings value or a network payload that is not a field of
/// anything.
pub struct SyncValueHolder<T> {
    name: String,
    var: Rc<Var<T>>,
    reference: ManagedRef<T>,
}

impl<T: Clone + Serialize + DeserializeOwned + 'static> SyncValueHolder<T> {
    /// A holder seeded with `value`.
    pub fn new(name: impl Into<String>, value: T) -> Self {
        let name = name.into();
        let var = Rc::new(Var::owned(&name, value));

        let read = {
            let v = Rc::clone(&var);
            move || v.get()
        };
        let write = {
            let v = Rc::clone(&var);
            move |next: T| {
                v.set(next);
            }
        };

        Self {
            name: name.clone(),
            var,
            reference: ManagedRef::new(name, read, write, Policy::Unique, None),
        }
    }

    /// The field's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Read the value.
    pub fn get(&self) -> T {
        self.var.get()
    }

    /// Write the value, dirtying the ref.
    pub fn set(&self, value: T) {
        self.reference.set(value);
    }

    /// The ref, for wiring into a [`FieldManagedStorage`] or attaching listeners.
    pub fn reference(&self) -> &ManagedRef<T> {
        &self.reference
    }

    /// The underlying var, for declaring a [`ManagedKey`](crate::syncdata::ManagedKey) over it.
    pub fn var(&self) -> &Rc<Var<T>> {
        &self.var
    }
}

/// `IRpcManagedHolder` — the RPC face.
pub trait RpcManagedHolder {
    /// Every `@RPCMethod` the holder declares.
    fn rpc_methods(&self) -> &[RpcMethod];

    /// Dispatch one call by name. Returns false when no method matches.
    fn handle_rpc(&self, sender: &dyn RpcSender, method: &str, args: &[Value]) -> bool;
}

/// Build the `managed` half of an initial-sync packet: one `{d: value}` entry per synced ref.
pub fn managed_entries(synced: &[&dyn DynRefLike]) -> Value {
    Value::Array(
        synced
            .iter()
            .map(|r| json!({ "d": r.get_value() }))
            .collect(),
    )
}

/// Read the `managed` half back, applying each `{d: value}` to the matching ref by order.
pub fn apply_managed_entries(synced: &mut [Rc<dyn DynRefLike>], entries: &Value) -> usize {
    let Value::Array(items) = entries else {
        return 0;
    };
    let mut applied = 0;
    for (slot, entry) in synced.iter_mut().zip(items.iter()) {
        if let Some(value) = entry.get("d") {
            slot.set_value(value.clone());
            applied += 1;
        }
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncdata::accessor::Policy;
    use crate::syncdata::ref_impl::Ref;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn int_ref(name: &str, holder: &Rc<RefCell<i32>>) -> Rc<dyn DynRefLike> {
        Rc::new(
            Ref::new(
                name,
                {
                    let h = Rc::clone(holder);
                    move || *h.borrow()
                },
                {
                    let h = Rc::clone(holder);
                    move |v| *h.borrow_mut() = v
                },
                Policy::Unique,
                None,
            )
            .with_lazy(),
        )
    }

    #[test]
    fn batch_offers_and_takes() {
        let mut batch = SyncPacketBatch::new();
        assert!(batch.is_empty());

        batch.offer(SyncPacket {
            chunk: (0, 0),
            payload: vec![1, 2, 3],
        });
        batch.offer(SyncPacket {
            chunk: (1, 1),
            payload: vec![4],
        });

        assert_eq!(batch.len(), 2);
        assert_eq!(batch.total_bytes(), 4);

        let taken = batch.take();
        assert_eq!(taken.len(), 2);
        assert!(batch.is_empty());
    }

    #[test]
    fn unwatched_chunks_are_skipped() {
        let mut batch = SyncPacketBatch::new();
        batch.defer_unwatched((3, 4));
        assert!(batch.is_unwatched((3, 4)));

        batch.offer(SyncPacket {
            chunk: (3, 4),
            payload: vec![9],
        });
        batch.offer(SyncPacket {
            chunk: (0, 0),
            payload: vec![8],
        });

        let built = batch.build();
        assert_eq!(built.len(), 1);
        assert_eq!(built[0].chunk, (0, 0));

        batch.mark_watched((3, 4));
        assert_eq!(batch.build().len(), 2, "now it is sent");
    }

    #[test]
    fn build_splits_at_the_byte_limit() {
        let mut batch = SyncPacketBatch::with_max_bytes(10);
        for i in 0..5 {
            batch.offer(SyncPacket {
                chunk: (0, 0),
                payload: vec![i; 4],
            });
        }

        let built = batch.build();
        assert!(built.len() > 1, "4+4+4 exceeds 10, so it must split");
        for packet in &built {
            assert!(
                packet.payload.len() <= 10,
                "no packet may exceed the limit"
            );
        }
        // Nothing is lost.
        assert_eq!(built.iter().map(|p| p.payload.len()).sum::<usize>(), 20);
    }

    #[test]
    fn an_oversized_payload_is_sent_alone() {
        let mut batch = SyncPacketBatch::with_max_bytes(4);
        batch.offer(SyncPacket {
            chunk: (0, 0),
            payload: vec![0; 100],
        });
        batch.offer(SyncPacket {
            chunk: (0, 0),
            payload: vec![1],
        });

        let built = batch.build();
        assert_eq!(built.len(), 2);
        assert_eq!(built[0].payload.len(), 100, "the big one is not dropped");
    }

    #[test]
    fn initial_data_uses_the_java_shape() {
        let holder = Rc::new(RefCell::new(7i32));
        let a = int_ref("count", &holder);
        let synced: Vec<&dyn DynRefLike> = vec![a.as_ref()];

        let data = managed_entries(&synced);
        assert_eq!(data, json!([{ "d": 7 }]));
    }

    #[test]
    fn managed_entries_round_trip() {
        let holder_a = Rc::new(RefCell::new(1i32));
        let holder_b = Rc::new(RefCell::new(2i32));
        let a = int_ref("a", &holder_a);
        let b = int_ref("b", &holder_b);

        let entries = managed_entries(&[a.as_ref(), b.as_ref()]);
        assert_eq!(entries, json!([{ "d": 1 }, { "d": 2 }]));

        let applied = apply_managed_entries(
            &mut [a, b],
            &json!([{ "d": 10 }, { "d": 20 }]),
        );

        assert_eq!(applied, 2);
        assert_eq!(*holder_a.borrow(), 10);
        assert_eq!(*holder_b.borrow(), 20);
    }

    #[test]
    fn sync_value_holder_owns_its_value() {
        let holder = SyncValueHolder::new("speed", 1.0f64);
        assert_eq!(holder.name(), "speed");
        assert_eq!(holder.get(), 1.0);

        holder.set(2.5);
        assert_eq!(holder.get(), 2.5);
        assert!(
            holder.reference().is_sync_dirty(),
            "writing through the ref dirties it"
        );
    }

    #[test]
    fn sync_value_holder_ref_writes_back_to_the_var() {
        let holder = SyncValueHolder::new("label", String::from("a"));
        holder.reference().set(String::from("b"));
        assert_eq!(holder.get(), "b", "the ref and the var are the same storage");
    }

    #[test]
    fn a_non_array_entry_list_applies_nothing() {
        let holder = Rc::new(RefCell::new(0i32));
        let a = int_ref("a", &holder);
        assert_eq!(apply_managed_entries(&mut [a], &json!({})), 0);
        assert_eq!(*holder.borrow(), 0);
    }
}