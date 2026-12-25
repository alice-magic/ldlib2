//! `com.lowdragmc.lowdraglib2.syncdata.holder` — sending, saving and calling what a storage holds.
//!
//! As in Java these are interfaces that do the work in default methods. A type says where its
//! [storage](ManagedHolder::root_storage) is, and has the rest:
//!
//! | Java | Here |
//! |---|---|
//! | `IManagedHolder` | [`ManagedHolder`]. The level and the chunk are the caller's |
//! | `ISyncMangedHolder` | [`SyncHolder`] |
//! | `IPersistManagedHolder` | [`PersistManagedHolder`] |
//! | `IRPCManagedHolder` | [`RpcManagedHolder`] |
//! | `SyncPacketBatch`, `SPacketAutoSyncBlockEntities.pack` | [`SyncPacketBatch`] |
//! | `SyncValueHolder` | [`SyncValueHolder`] |
//! | `blockentity/` | [`BlockEntityHolder`](crate::syncdata::BlockEntityHolder) |
//!
//! There is no network here, so nothing is sent. What Java makes a packet of is returned: a
//! [`SyncUpdate`], or the bytes of a call. Where Java throws because the two sides do not agree on what
//! the fields are, the methods here return false or an error, and change nothing they cannot make
//! sense of.
//!
//! Nor is there a thread. A holder is `Rc`s, and cannot be on [the one there is](crate::async) for what
//! can. Whoever has the holders calls [`SyncPacketBatch::sync`] for each, every tick.

use crate::syncdata::accessor::Accessor;
use crate::syncdata::bitset::BitSet;
use crate::syncdata::field::KeyFlags;
use crate::syncdata::r#ref::{FieldContent, Ref};
use crate::syncdata::rpc::{BoundRpc, RpcError, RpcSender};
use crate::syncdata::storage::{ManagedStorage, apply_changes};
use crate::syncdata::var::Var;
use crate::syncdata::wire::{Reader, Writer};
use crate::utils::tag::TagUtils;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

/// `ChunkPos`.
pub type ChunkPos = (i32, i32);

/// `IManagedHolder`.
pub trait ManagedHolder {
    /// `getRootStorage`.
    fn root_storage(&self) -> Rc<dyn ManagedStorage>;
}

/// What changed in a holder, which is what `createSyncPacket` is given.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncUpdate {
    /// Which of the synced fields are in it.
    pub changed: BitSet,
    /// Their values, in that order.
    pub data: Vec<u8>,
    /// What [`SyncHolder::write_custom_sync_data`] wrote.
    pub extra: Map<String, Value>,
}

impl SyncUpdate {
    /// `Entry.write`.
    pub fn write(&self, writer: &mut Writer) {
        writer.write_bytes(&self.changed.to_bytes());
        writer.write_bytes(&self.data);
        writer.write_bool(!self.extra.is_empty());
        if !self.extra.is_empty() {
            writer.write_value(&Value::Object(self.extra.clone()));
        }
    }

    /// `Entry.read`. `None` when it was damaged on the way.
    pub fn read(reader: &mut Reader<'_>) -> Option<Self> {
        let changed = BitSet::from_bytes(&reader.read_bytes());
        let data = reader.read_bytes();
        let extra = match reader.read_bool().then(|| reader.read_value()) {
            Some(Value::Object(extra)) => extra,
            _ => Map::new(),
        };
        let update = Self {
            changed,
            data,
            extra,
        };
        (!reader.has_failed()).then_some(update)
    }

    /// `Entry.sizeBound` — at least as many bytes as it takes, with a position and a type before it.
    pub fn size_bound(&self) -> usize {
        let mut writer = Writer::new();
        self.write(&mut writer);
        32 + writer.as_bytes().len()
    }
}

/// `ISyncMangedHolder`.
pub trait SyncHolder: ManagedHolder {
    /// `writeCustomSyncData` — adds to every sync, the initial one included.
    ///
    /// **Deviation.** For a [`SyncPacketBatch`] Java calls this at the end of the period. Here it goes
    /// with the fields it is sent with, when they are read.
    fn write_custom_sync_data(&self, _out: &mut Map<String, Value>) {}

    /// `readCustomSyncData` — reads what [`write_custom_sync_data`](Self::write_custom_sync_data) wrote.
    fn read_custom_sync_data(&self, _data: &Map<String, Value>) {}

    /// The first half of `sync` — looks which fields changed. They count as changed for saving from here
    /// on, whether they are sent or not. Returns whether there is anything to send.
    fn detect_changes(&self) -> bool {
        let storage = self.root_storage();
        for field in storage.non_lazy_fields() {
            field.update();
        }
        storage.has_dirty_sync_fields()
    }

    /// The second half of `sync` — takes what is dirty, or everything when `force` is set. `None` when
    /// that is nothing.
    fn take_update(&self, force: bool) -> Option<SyncUpdate> {
        let storage = self.root_storage();
        if !force && !storage.has_dirty_sync_fields() {
            return None;
        }
        let mut update = SyncUpdate::default();
        let mut writer = Writer::new();
        for (i, field) in storage.sync_fields().iter().enumerate() {
            if force || field.is_sync_dirty() {
                update.changed.set(i);
                field.read_sync_to_stream(&mut writer);
                field.clear_sync_dirty();
            }
        }
        update.data = writer.into_bytes();
        self.write_custom_sync_data(&mut update.extra);
        Some(update)
    }

    /// `sync(force)` — what is to be sent to everyone who sees the holder.
    ///
    /// The first one has every field in it, changed or not: a new field is dirty. Of an object in a
    /// field only what is dirty in it is sent, with `force` as well.
    ///
    /// **Deviation.** Java says that `force` syncs all fields, and does so only if one of them changed.
    /// Here it always does.
    fn sync(&self, force: bool) -> Option<SyncUpdate> {
        self.detect_changes();
        self.take_update(force)
    }

    /// `passivelySync`.
    fn passively_sync(&self) -> Option<SyncUpdate> {
        self.sync(false)
    }

    /// `handleSyncPacket` — writes an update into the fields, and tells their listeners. False when some
    /// of it could not be read. The fields that was for are as they were.
    fn handle_sync_packet(&self, update: &SyncUpdate) -> bool {
        let mut reader = Reader::new(&update.data);
        let is_read = apply_changes(&*self.root_storage(), &update.changed, &mut reader);
        self.read_custom_sync_data(&update.extra);
        is_read
    }

    /// `serializeInitialData` — everything a client needs that sees the holder for the first time, as
    /// `{"custom": …, "managed": [{"d": …}, …]}`. An empty part is left out.
    fn serialize_initial_data(&self) -> Map<String, Value> {
        let mut out = Map::new();
        let mut custom = Map::new();
        self.write_custom_sync_data(&mut custom);
        if !custom.is_empty() {
            out.insert("custom".into(), custom.into());
        }
        let fields = self.root_storage().sync_fields();
        if !fields.is_empty() {
            let entry = |field: &Rc<Ref>| json!({"d": field.read_initial_sync()});
            out.insert("managed".into(), fields.iter().map(entry).collect());
        }
        out
    }

    /// `deserializeInitialData`. False when some of it could not be read, and with that all of
    /// `managed` when it does not have as many entries as there are fields.
    fn deserialize_initial_data(&self, data: &Map<String, Value>) -> bool {
        let empty = Map::new();
        let custom = data.get("custom").and_then(Value::as_object);
        self.read_custom_sync_data(custom.unwrap_or(&empty));
        let fields = self.root_storage().sync_fields();
        let entries = data.get("managed").and_then(Value::as_array);
        let entries = entries.map_or(&[][..], |entries| entries);
        if entries.len() != fields.len() {
            return false;
        }
        let mut is_read = true;
        for (field, entry) in fields.iter().zip(entries) {
            is_read &= entry.get("d").is_some_and(|d| field.write_initial_sync(d));
        }
        is_read
    }
}

/// `IPersistManagedHolder`.
pub trait PersistManagedHolder: ManagedHolder {
    /// `saveCustomPersistedData` — adds to every save.
    fn save_custom_persisted_data(&self, _out: &mut Map<String, Value>, _for_drop: bool) {}

    /// `loadCustomPersistedData` — reads what
    /// [`save_custom_persisted_data`](Self::save_custom_persisted_data) wrote.
    fn load_custom_persisted_data(&self, _data: &Map<String, Value>) {}

    /// `saveManagedPersistentData` — saves the `@Persisted` fields into `tag`, under `managed`. For what
    /// a broken block drops it is only those that are `@DropSaved` too.
    ///
    /// False when there is no place for a field, as there is none for `a.b` once `a` is a number.
    fn save_managed_persistent_data(&self, tag: &mut Map<String, Value>, for_drop: bool) -> bool {
        let mut managed = Map::new();
        let mut is_saved = true;
        for field in self.root_storage().persisted_fields() {
            if !for_drop || field.flags().drop_saved {
                let (key, value) = (field.persisted_key(), field.read_persisted());
                is_saved &= TagUtils::set_tag_extended(&mut managed, &key, value);
            }
        }
        let mut custom = Map::new();
        self.save_custom_persisted_data(&mut custom, for_drop);
        if !custom.is_empty() {
            managed.insert("custom".into(), custom.into());
        }
        if !managed.is_empty() {
            tag.insert("managed".into(), managed.into());
        }
        is_saved
    }

    /// `loadManagedPersistentData`. A field that was not saved is left as it is. False when one was, and
    /// cannot be read.
    fn load_managed_persistent_data(&self, tag: &Map<String, Value>) -> bool {
        let empty = Map::new();
        let part = |of: &Map<String, Value>, key| of.get(key).and_then(Value::as_object).cloned();
        let managed = part(tag, "managed").unwrap_or_default();
        let mut is_read = true;
        for field in self.root_storage().persisted_fields() {
            if let Some(saved) = TagUtils::get_tag_extended(&managed, &field.persisted_key()) {
                is_read &= field.write_persisted(saved);
            }
        }
        self.load_custom_persisted_data(&part(&managed, "custom").unwrap_or(empty));
        is_read
    }
}

/// `IRPCManagedHolder`.
///
/// An object is named by its place among [`ManagedStorage::rpc_methods`], as it is in Java by that in
/// `getManaged`. For a holder that is one object that is 0.
pub trait RpcManagedHolder: ManagedHolder {
    /// `getRPCMethod`.
    fn rpc_method(&self, object: u64, name: &str) -> Result<BoundRpc, RpcError> {
        let objects = self.root_storage().rpc_methods();
        let methods = usize::try_from(object).ok().and_then(|i| objects.get(i));
        let methods = methods.ok_or(RpcError::UnknownObject(object))?;
        let method = methods.iter().find(|method| method.meta().name == name);
        method
            .cloned()
            .ok_or_else(|| RpcError::UnknownMethod(name.to_owned()))
    }

    /// `parseArgs2Bytes` — a call, for `rpcToServer`, `rpcToPlayer` or `rpcToTracking` to send.
    fn encode_rpc(&self, object: u64, name: &str, args: &[Value]) -> Result<Vec<u8>, RpcError> {
        let method = self.rpc_method(object, name)?;
        let mut writer = Writer::new();
        writer.write_var_int(object);
        writer.write_str(name);
        method.meta().write_args(&mut writer, args)?;
        Ok(writer.into_bytes())
    }

    /// `handleRPCPacket` — makes the call that [`encode_rpc`](Self::encode_rpc) wrote.
    fn handle_rpc_packet(&self, sender: &RpcSender, data: &[u8]) -> Result<(), RpcError> {
        let mut reader = Reader::new(data);
        let object = reader.read_var_int();
        let name = reader.read_str();
        if reader.has_failed() {
            return Err(RpcError::Malformed);
        }
        self.rpc_method(object, &name)?.invoke(sender, &mut reader)
    }
}

/// `SyncPacketBatch` — the updates of one period, by chunk. Nothing is put together for a chunk that
/// nobody watched the last time it was asked.
///
/// `K` is what tells one holder from another where the updates are received, such as its position.
///
/// Java makes one per period, and keeps who watches what per level in a static. This one is kept for as
/// long as the level is.
pub struct SyncPacketBatch<K> {
    updates: BTreeMap<ChunkPos, Vec<(K, SyncUpdate)>>,
    /// `UNWATCHED` — the chunks nobody watched when [`send`](Self::send) last looked.
    unwatched: HashSet<ChunkPos>,
}

impl<K> Default for SyncPacketBatch<K> {
    fn default() -> Self {
        Self {
            updates: BTreeMap::new(),
            unwatched: HashSet::new(),
        }
    }
}

impl<K> SyncPacketBatch<K> {
    /// `MAX_PACKET_BYTES`.
    pub const MAX_PACKET_BYTES: usize = 256 * 1024;

    /// A batch without updates. Every chunk may be watched.
    pub fn new() -> Self {
        Self::default()
    }

    /// `ISyncMangedHolder.sync`, from an async period: puts what changed in `holder` into the batch.
    /// Returns whether there was anything.
    ///
    /// While nobody watches the chunk the changes stay marked, unless `force` is set. Whoever starts to
    /// watch it gets them with the values the fields have by then.
    pub fn sync(
        &mut self,
        holder: &(impl SyncHolder + ?Sized),
        key: K,
        chunk: ChunkPos,
        force: bool,
    ) -> bool {
        let has_changes = holder.detect_changes();
        if !force && (!has_changes || self.defer_unwatched(chunk)) {
            return false;
        }
        let update = holder.take_update(force);
        update
            .map(|update| self.offer(chunk, key, update))
            .is_some()
    }

    /// `offer`.
    pub fn offer(&mut self, chunk: ChunkPos, key: K, update: SyncUpdate) {
        self.updates.entry(chunk).or_default().push((key, update));
    }

    /// `deferUnwatched` — whether nobody watched `chunk`, so that a change in it can wait. If so,
    /// [`send`](Self::send) looks at it again.
    pub fn defer_unwatched(&mut self, chunk: ChunkPos) -> bool {
        let can_wait = self.unwatched.contains(&chunk);
        if can_wait {
            self.updates.entry(chunk).or_default();
        }
        can_wait
    }

    /// `run` — the end of the period. Asks for each chunk whether anybody watches it, and gives `send`
    /// the [packets](Self::pack) for those that are.
    ///
    /// The updates for one nobody watches are gone. Its fields are synced as a whole to whoever comes to
    /// see it.
    pub fn send(
        &mut self,
        is_watched: impl Fn(ChunkPos) -> bool,
        mut send: impl FnMut(ChunkPos, Vec<Vec<(K, SyncUpdate)>>),
    ) {
        for (chunk, updates) in std::mem::take(&mut self.updates) {
            if !is_watched(chunk) {
                self.unwatched.insert(chunk);
                continue;
            }
            self.unwatched.remove(&chunk);
            if !updates.is_empty() {
                send(chunk, Self::pack(updates, Self::MAX_PACKET_BYTES));
            }
        }
    }

    /// `SPacketAutoSyncBlockEntities.pack` — as few packets as it takes for none to be larger than
    /// `max_bytes`, in order. An update that is larger by itself has one of its own.
    pub fn pack(updates: Vec<(K, SyncUpdate)>, max_bytes: usize) -> Vec<Vec<(K, SyncUpdate)>> {
        let mut packets: Vec<Vec<_>> = Vec::new();
        let mut size = 0;
        for (key, update) in updates {
            let added = update.size_bound();
            match packets.last_mut() {
                Some(packet) if size + added <= max_bytes => {
                    packet.push((key, update));
                    size += added;
                }
                _ => {
                    packets.push(vec![(key, update)]);
                    size = added;
                }
            }
        }
        packets
    }
}

/// `SyncValueHolder<T>` — a value that is synced and is no field of anything.
pub struct SyncValueHolder<T> {
    var: Rc<Var<T>>,
    reference: Rc<Ref>,
}

impl<T: Clone + Serialize + DeserializeOwned + 'static> SyncValueHolder<T> {
    /// `new SyncValueHolder(name, type, value)`.
    pub fn new(name: impl Into<String>, value: T) -> Self {
        let var = Rc::new(Var::owned(value));
        let (read, write) = (Rc::clone(&var), Rc::clone(&var));
        let set = move |value| {
            write.set(value);
        };
        let field = Var::field(move || read.get(), Some(set));
        let flags = KeyFlags {
            dest_sync: true,
            ..KeyFlags::default()
        };
        let content = FieldContent::new(field, &Accessor::unique());
        Self {
            var,
            reference: Rc::new(Ref::new(name, flags, content)),
        }
    }

    /// `managedKey.getName()`.
    pub fn name(&self) -> &str {
        self.reference.name()
    }

    /// `getValue`.
    pub fn get(&self) -> T {
        self.var.get()
    }

    /// `setValue`. The ref finds out when it is [updated](Ref::update).
    pub fn set(&self, value: T) {
        self.var.set(value);
    }

    /// `ref`.
    pub fn reference(&self) -> &Rc<Ref> {
        &self.reference
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncdata::accessor::Accessor;
    use crate::syncdata::field::{FieldHolder, FieldRefs, ManagedKey};
    use crate::syncdata::rpc::{RpcArgMeta, RpcMethod, RpcMethodMeta};
    use crate::syncdata::storage::{FieldManagedStorage, MultiManagedStorage};
    use crate::syncdata::{MarkFn, TypeDesc};
    use std::cell::RefCell;

    #[derive(Clone, Debug, Default, PartialEq)]
    struct State {
        energy: i32,
        owner: Option<String>,
        reach: f32,
        note: String,
    }

    struct Machine {
        state: Rc<RefCell<State>>,
        storage: Rc<dyn ManagedStorage>,
    }

    impl ManagedHolder for Machine {
        fn root_storage(&self) -> Rc<dyn ManagedStorage> {
            Rc::clone(&self.storage)
        }
    }

    impl SyncHolder for Machine {
        fn write_custom_sync_data(&self, out: &mut Map<String, Value>) {
            let note = self.state.borrow().note.clone();
            if !note.is_empty() {
                out.insert("note".into(), note.into());
            }
        }

        fn read_custom_sync_data(&self, data: &Map<String, Value>) {
            if let Some(note) = data.get("note").and_then(Value::as_str) {
                self.state.borrow_mut().note = note.into();
            }
        }
    }

    impl PersistManagedHolder for Machine {
        fn save_custom_persisted_data(&self, out: &mut Map<String, Value>, _for_drop: bool) {
            self.write_custom_sync_data(out);
        }

        fn load_custom_persisted_data(&self, data: &Map<String, Value>) {
            self.read_custom_sync_data(data);
        }
    }

    impl RpcManagedHolder for Machine {}

    fn key<T: Clone + Serialize + DeserializeOwned + 'static>(
        name: &str,
        get: fn(&State) -> T,
        set: fn(&mut State, T),
    ) -> ManagedKey<T, State> {
        ManagedKey::new(
            name,
            move |s: &Rc<RefCell<State>>| get(&s.borrow()),
            Some(move |s: &Rc<RefCell<State>>, value| set(&mut s.borrow_mut(), value)),
            Accessor::unique(),
        )
        .persisted()
    }

    fn fields() -> FieldHolder<State> {
        let mut fields = FieldHolder::new("State");
        let energy = key("energy", |s| s.energy, |s, v| s.energy = v);
        fields.push(Rc::new(energy.dest_sync()));
        let owner = key("owner", |s| s.owner.clone(), |s, v| s.owner = v);
        let owner = owner.persistent_key("info.owner").drop_saved();
        fields.push(Rc::new(owner.dest_sync()));
        let reach = key("reach", |s| s.reach, |s, v| s.reach = v);
        fields.push(Rc::new(reach.persistent_key("info.reach")));
        let amount = RpcArgMeta {
            name: "amount".into(),
            ty: TypeDesc::Named("Int"),
        };
        let charge = RpcMethodMeta::new("charge", vec![amount]);
        fields.push_rpc(RpcMethod::new(
            charge,
            |s: &Rc<RefCell<State>>, sender, args| {
                let amount = args[0].as_i64().unwrap_or_default() as i32;
                s.borrow_mut().energy += if sender.is_server() { amount } else { -amount };
            },
        ));
        fields
    }

    fn machine(state: State) -> Machine {
        let state = Rc::new(RefCell::new(state));
        let storage = FieldManagedStorage::new(fields().create_refs(&state));
        Machine {
            state,
            storage: Rc::new(storage),
        }
    }

    fn full() -> State {
        State {
            energy: 5,
            owner: Some("me".into()),
            reach: f32::INFINITY,
            note: "custom".into(),
        }
    }

    /// A holder that declares nothing.
    fn empty() -> Machine {
        Machine {
            storage: Rc::new(FieldManagedStorage::new(FieldRefs::default())),
            ..machine(State::default())
        }
    }

    #[test]
    fn a_sync_carries_what_changed_since_the_last() {
        let (server, client) = (machine(State::default()), machine(State::default()));
        assert_eq!(server.passively_sync(), None, "nothing changed yet");

        server.state.borrow_mut().energy = 7;
        let first = server.passively_sync().unwrap();
        assert_eq!(first.changed.count(), 2, "nobody has the others");
        assert_eq!(server.passively_sync(), None);

        *server.state.borrow_mut() = full();
        server.state.borrow_mut().energy = 7;
        let update = server.passively_sync().unwrap();
        assert_eq!(update.changed.iter_ones().collect::<Vec<_>>(), [1]);
        let mut writer = Writer::new();
        update.write(&mut writer);
        let received = SyncUpdate::read(&mut Reader::new(writer.as_bytes())).unwrap();
        assert_eq!(received, update);
        let cut_short = &writer.as_bytes()[..writer.as_bytes().len() - 1];
        assert_eq!(SyncUpdate::read(&mut Reader::new(cut_short)), None);
        assert!(writer.as_bytes().len() <= update.size_bound());

        assert!(client.handle_sync_packet(&received));
        let state = client.state.borrow().clone();
        assert_eq!((state.energy, state.owner), (0, Some("me".into())));
        assert_eq!((state.note.as_str(), state.reach), ("custom", 0.0));
    }

    #[test]
    fn a_forced_sync_carries_everything() {
        let server = machine(full());
        server.sync(true);
        let update = server.sync(true).unwrap();
        assert_eq!(update.changed.count(), 2);
        assert!(!server.root_storage().has_dirty_sync_fields());
    }

    #[test]
    fn a_broken_update_does_as_much_as_it_can() {
        let update = machine(full()).sync(true).unwrap();
        let client = machine(State::default());
        let cut_short = SyncUpdate {
            data: update.data[..2].to_vec(),
            ..update.clone()
        };
        assert!(!client.handle_sync_packet(&cut_short));
        assert_eq!(
            (client.state.borrow().energy, &client.state.borrow().owner),
            (5, &None)
        );

        let mut writer = Writer::new();
        writer.write_value(&json!("no number"));
        writer.write_value(&json!("me"));
        let mistyped = SyncUpdate {
            data: writer.into_bytes(),
            ..update
        };
        assert!(!client.handle_sync_packet(&mistyped));
        assert_eq!(client.state.borrow().energy, 5);
        assert_eq!(client.state.borrow().owner.as_deref(), Some("me"));
    }

    #[test]
    fn what_was_damaged_on_the_way_is_not_written() {
        let client = machine(full());
        for data in [
            vec![3],
            vec![9, 0],
            vec![6, 200],
            vec![5, 1, 2],
            vec![7, 2, 0],
        ] {
            for changed in [0b01, 0b10] {
                let update = SyncUpdate {
                    changed: BitSet::from_bytes(&[changed]),
                    data: data.clone(),
                    extra: Map::new(),
                };
                assert!(!client.handle_sync_packet(&update), "{data:?}");
                assert_eq!(*client.state.borrow(), full(), "{data:?}");
            }
        }
        let no_values = json!({"managed": [5, {}]});
        assert!(!client.deserialize_initial_data(no_values.as_object().unwrap()));
        assert_eq!(*client.state.borrow(), full());
    }

    #[test]
    fn a_new_client_gets_everything_that_is_synced() {
        let sent = machine(full()).serialize_initial_data();
        let expected = json!({"custom": {"note": "custom"}, "managed": [{"d": 5}, {"d": "me"}]});
        assert_eq!(Value::Object(sent.clone()), expected);
        let client = machine(State::default());
        assert!(client.deserialize_initial_data(&sent));
        let expected = State {
            reach: 0.0,
            ..full()
        };
        assert_eq!(*client.state.borrow(), expected);

        let client = machine(State::default());
        let other = json!({"managed": [{"d": 5}]});
        assert!(!client.deserialize_initial_data(other.as_object().unwrap()));
        assert_eq!(
            *client.state.borrow(),
            State::default(),
            "of another version"
        );
    }

    #[test]
    fn a_save_comes_back() {
        let mut saved = Map::new();
        assert!(machine(full()).save_managed_persistent_data(&mut saved, false));
        let managed = json!({
            "energy": 5, "info": {"owner": "me", "reach": f64::MAX}, "custom": {"note": "custom"},
        });
        assert_eq!(saved.get("managed"), Some(&managed));
        let loaded = machine(State::default());
        assert!(loaded.load_managed_persistent_data(&saved));
        assert_eq!(*loaded.state.borrow(), full());
        assert!(loaded.detect_changes(), "whoever sees it has to be told");

        // Whatever is missing or makes no sense stays.
        let odd = json!({"managed": {"energy": "much", "info": {"owner": "you"}}});
        assert!(!loaded.load_managed_persistent_data(odd.as_object().unwrap()));
        let state = loaded.state.borrow().clone();
        assert_eq!((state.energy, state.owner.as_deref()), (5, Some("you")));
        assert_eq!(state.reach, f32::INFINITY);
        assert!(loaded.load_managed_persistent_data(&Map::new()));
    }

    #[test]
    fn a_dropped_item_keeps_only_what_is_for_it() {
        let mut saved = Map::new();
        machine(full()).save_managed_persistent_data(&mut saved, true);
        let managed = json!({"info": {"owner": "me"}, "custom": {"note": "custom"}});
        assert_eq!(saved.get("managed"), Some(&managed));
    }

    #[test]
    fn an_empty_holder_has_nothing_to_say() {
        let holder = empty();
        assert!(!holder.detect_changes());
        assert_eq!(holder.passively_sync(), None);
        assert_eq!(holder.sync(true), Some(SyncUpdate::default()));
        assert!(holder.serialize_initial_data().is_empty());
        assert!(holder.deserialize_initial_data(&Map::new()));
        assert!(holder.handle_sync_packet(&SyncUpdate::default()));
        let mut saved = Map::new();
        assert!(holder.save_managed_persistent_data(&mut saved, false));
        assert!(saved.is_empty() && holder.load_managed_persistent_data(&saved));
        let error = holder.encode_rpc(0, "charge", &[]).unwrap_err();
        assert_eq!(error, RpcError::UnknownMethod("charge".into()));
    }

    #[test]
    fn a_call_reaches_the_object_it_is_for() {
        let (first, second) = (machine(State::default()), machine(State::default()));
        let multi = MultiManagedStorage::new();
        multi.attach(first.root_storage());
        multi.attach(second.root_storage());
        let both = Machine {
            state: Rc::default(),
            storage: Rc::new(multi),
        };
        let call = both.encode_rpc(1, "charge", &[json!(3)]).unwrap();
        both.handle_rpc_packet(&RpcSender::Server, &call).unwrap();
        assert_eq!(
            (first.state.borrow().energy, second.state.borrow().energy),
            (0, 3)
        );

        let unknown = both.encode_rpc(2, "charge", &[json!(3)]);
        assert_eq!(unknown, Err(RpcError::UnknownObject(2)));
        let count = both.encode_rpc(0, "charge", &[]);
        assert_eq!(count, Err(RpcError::ArgumentCount { expected: 1 }));
        for garbage in [&[][..], &[0], &[255; 40], &call[..call.len() - 1]] {
            assert!(both.handle_rpc_packet(&RpcSender::Server, garbage).is_err());
        }
        assert_eq!(second.state.borrow().energy, 3);
    }

    fn sized(bytes: usize) -> SyncUpdate {
        SyncUpdate {
            data: vec![0; bytes],
            ..SyncUpdate::default()
        }
    }

    #[test]
    fn a_packet_is_as_full_as_it_may_be() {
        let packed = |sizes: &[usize], max| {
            let updates = sizes.iter().enumerate().map(|(i, size)| (i, sized(*size)));
            let packets = SyncPacketBatch::pack(updates.collect(), max);
            let keys = |packet: &Vec<(usize, _)>| packet.iter().map(|p| p.0).collect();
            packets.iter().map(keys).collect::<Vec<Vec<_>>>()
        };
        let two = 2 * sized(100).size_bound();
        assert_eq!(packed(&[100; 5], two), [vec![0, 1], vec![2, 3], vec![4]]);
        assert_eq!(
            packed(&[100, 9000, 100], two),
            [[0], [1], [2]],
            "it is not dropped"
        );
        assert!(packed(&[], two).is_empty());
    }

    #[test]
    fn a_change_waits_while_nobody_watches() {
        let holder = machine(State::default());
        let mut batch = SyncPacketBatch::new();
        let chunk = (3, -4);
        let sent = RefCell::new(Vec::new());
        let period = |batch: &mut SyncPacketBatch<char>, energy, is_watched, force| {
            holder.state.borrow_mut().energy = energy;
            let is_offered = batch.sync(&holder, 'k', chunk, force);
            batch.send(
                |_| is_watched,
                |chunk, packets| sent.borrow_mut().push((chunk, packets.concat().len())),
            );
            (is_offered, sent.take())
        };
        let once = vec![(chunk, 1)];
        assert_eq!(period(&mut batch, 0, true, false), (false, vec![]));
        assert_eq!(period(&mut batch, 1, true, false), (true, once.clone()));
        assert_eq!(
            period(&mut batch, 2, false, false),
            (true, vec![]),
            "found out too late"
        );
        assert_eq!(period(&mut batch, 3, false, false), (false, vec![]));
        assert!(
            holder.root_storage().has_dirty_sync_fields(),
            "it is still marked"
        );
        assert_eq!(period(&mut batch, 3, false, true), (true, vec![]), "forced");
        assert_eq!(
            period(&mut batch, 4, true, false),
            (false, vec![]),
            "somebody came"
        );
        assert_eq!(period(&mut batch, 4, true, false), (true, once));
    }

    #[test]
    fn a_value_can_be_its_own_holder() {
        let speed = SyncValueHolder::new("speed", 1.0f64);
        assert_eq!((speed.name(), speed.get()), ("speed", 1.0));
        speed.set(2.5);
        speed.reference().update();
        assert!(speed.reference().is_sync_dirty());
        assert!(!speed.reference().is_persisted_dirty());
        assert!(speed.reference().write_initial_sync(&json!(4.0)));
        assert_eq!(speed.get(), 4.0);
    }

    #[test]
    fn a_mark_function_of_ones_own_decides_what_is_sent() {
        /// Only whether there is any.
        struct Any;
        impl MarkFn<i32> for Any {
            fn obtain_mark(&self, value: &i32) -> Value {
                json!(*value > 0)
            }
            fn are_different(&self, mark: &Value, value: &i32) -> bool {
                *mark != json!(*value > 0)
            }
        }
        let state = Rc::new(RefCell::new(State::default()));
        let mut fields = FieldHolder::new("State");
        let read = |s: &Rc<RefCell<State>>| s.borrow().energy;
        let write = |s: &Rc<RefCell<State>>, v| s.borrow_mut().energy = v;
        let energy = ManagedKey::new("energy", read, Some(write), Accessor::marked(Rc::new(Any)));
        fields.push(Rc::new(energy.dest_sync()));
        let storage = Rc::new(FieldManagedStorage::new(fields.create_refs(&state)));
        let holder = Machine { state, storage };
        let sent = [1, 2, 0].map(|energy| {
            holder.state.borrow_mut().energy = energy;
            holder.passively_sync().is_some()
        });
        assert_eq!(sent, [true, false, true]);
    }
}
