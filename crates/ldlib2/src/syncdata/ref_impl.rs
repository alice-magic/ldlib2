//! `com.lowdragmc.lowdraglib2.syncdata.ref` — one field of one object, and whether it still has to be
//! synced or saved.
//!
//! A [`Ref`] is Java's `IRef` and `Ref`: the marks, who is told about them, and when a change counts.
//! *What* it refers to is a [`Content`], and there are two:
//!
//! | Java | Here |
//! |---|---|
//! | `DirectRef` `UniqueDirectRef` `MutableDirectRef` `ReadOnlyRef` | [`FieldContent`], a value and the [`MarkFn`] that notices it changing. They are apart in Java for how that is done, and for whether the instance is replaced; neither is up to the ref here, see [`accessor`](crate::syncdata::accessor) |
//! | `IArrayRef` `DirectArrayRef` `ReadOnlyArrayRef` | [`FieldContent`]. Java has a ref per element and, when one of them is dirty, marks the array, which is sent and saved whole |
//! | `IManagedReadOnlyRef` | [`ObjectContent`], an object with refs of its own |
//! | `ReadOnlyManagedRef` | either, in a [`Ref`] that has a [`ReadOnlyManaged`](crate::syncdata::ReadOnlyManaged) |
//!
//! # When a change counts
//!
//! Nothing tells a ref that its field changed. [`Ref::update`] looks, and is called for every field
//! that is not `@LazyManaged` whenever its holder syncs. A lazy one is only dirty when
//! [`mark_as_dirty`](Ref::mark_as_dirty) says so.
//!
//! `@ConditionalSynced` names a method that says whether to sync. While it says no, a change is saved
//! all the same but held back from the sync. It goes out once the method says yes. Marking a lazy
//! field does not ask it.
//!
//! # Forms
//!
//! What a ref reads comes in three: for the save, for a client that sees the holder for the first time,
//! and for one that has it and needs what changed. For a value the three are the same. An object saves
//! by name, syncs by position, and streams only what is dirty in it.
//!
//! Java's `writeRaw` is not here. Whoever has the type to call it with has the field as well.
//!
//! # `_NULL_`
//!
//! NBT has no null, and Java writes that text for one. So it is read as a null in a save and in the first
//! sync, which are the two that may have been NBT on the way: a save Java wrote, and the tag a chunk is sent
//! with. A field that cannot be null stays as it is. The price is Java's as well: a text field somebody typed
//! exactly that into is empty, or what it was, after a load.
//!
//! What is streamed never was NBT. Java has a bit there that says whether it is null, and here it is JSON's
//! own, so in a stream that text is a text. The same goes for the values of a UI, which are only ever
//! streamed: see [`gui::sync`](crate::gui::sync).

use crate::syncdata::accessor::Accessor;
use crate::syncdata::bitset::BitSet;
use crate::syncdata::field::KeyFlags;
use crate::syncdata::mark::MarkFn;
use crate::syncdata::storage::{ManagedStorage, apply_changes};
use crate::syncdata::value::{decode, encode};
use crate::syncdata::var::{ManagedVar, Var};
use crate::syncdata::wire::{Reader, Writer};
use crate::utils::codecs::is_empty_or_string_null;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// `BooleanConsumer`, for `setOnSyncListener` and `setOnPersistedListener`: the ref was marked, or its
/// mark was cleared. In Java the ref is caught by the lambda.
pub type MarkListener = Rc<dyn Fn(&Ref, bool)>;

/// What a [`Ref`] refers to. See [the module](self).
pub trait Content {
    /// The body of `updateSync` — whether it changed since the last time this was called.
    fn has_changed(&self, flags: KeyFlags) -> bool;

    /// Takes what is there as what was there the last time. Called when the object was replaced.
    fn settle(&self);

    /// `readPersisted`.
    fn read_persisted(&self) -> Value;

    /// `writePersisted`. False when `payload` is not something it can hold, and then it is as it was, or
    /// when a list or a map was [read without](decode) some of what is in it.
    fn write_persisted(&self, payload: &Value) -> bool;

    /// `readInitialSync`.
    fn read_initial_sync(&self) -> Value {
        self.read_persisted()
    }

    /// `writeInitialSync`. False as for [`write_persisted`](Self::write_persisted).
    fn write_initial_sync(&self, payload: &Value) -> bool {
        self.write_persisted(payload)
    }

    /// `readSyncToStream`.
    fn read_sync_to_stream(&self, writer: &mut Writer) {
        writer.write_value(&self.read_initial_sync());
    }

    /// `writeSyncFromStream`. False as for [`write_persisted`](Self::write_persisted), and also when the
    /// reader [failed](Reader::has_failed).
    fn write_sync_from_stream(&self, reader: &mut Reader<'_>) -> bool {
        let payload = reader.read_value();
        !reader.has_failed() && self.write_initial_sync(&payload)
    }

    /// Clears the marks of whatever is in it.
    fn clear_sync_dirty(&self) {}

    /// Clears the marks of whatever is in it.
    fn clear_persisted_dirty(&self) {}
}

/// A field with a value in it.
pub struct FieldContent<T> {
    var: Var<T>,
    mark: Rc<dyn MarkFn<T>>,
    /// `oldValue` and `oldValueMark`.
    old: RefCell<Value>,
}

impl<T: Serialize + DeserializeOwned + 'static> FieldContent<T> {
    /// `accessor.createRef`. The value there is now is not a change.
    pub fn new(var: Var<T>, accessor: &Accessor<T>) -> Self {
        let mark = accessor.mark();
        let old = RefCell::new(mark.obtain_mark(&var.get()));
        Self { var, mark, old }
    }

    fn write(&self, payload: &Value) -> bool {
        let read = decode(payload);
        read.is_some_and(|(value, is_whole)| self.var.set(value) && is_whole)
    }
}

impl<T: Serialize + DeserializeOwned + 'static> Content for FieldContent<T> {
    fn has_changed(&self, _: KeyFlags) -> bool {
        let value = self.var.get();
        let new = self.mark.update_mark(&self.old.borrow(), &value);
        new.map(|new| self.old.replace(new)).is_some()
    }

    fn settle(&self) {
        self.old.replace(self.mark.obtain_mark(&self.var.get()));
    }

    fn read_persisted(&self) -> Value {
        encode(&self.var.get())
    }

    fn write_persisted(&self, payload: &Value) -> bool {
        let is_null = is_empty_or_string_null(payload);
        self.write(if is_null { &Value::Null } else { payload })
    }

    fn write_sync_from_stream(&self, reader: &mut Reader<'_>) -> bool {
        let payload = reader.read_value();
        !reader.has_failed() && self.write(&payload)
    }
}

/// A field with an object in it that has managed fields itself. `getManaged().getSyncStorage()` is
/// asked for each time, since the object can be another one. There is none while the field is null.
pub struct ObjectContent {
    storage: Box<dyn Fn() -> Option<Rc<dyn ManagedStorage>>>,
    /// `seenSyncMarks`.
    seen: Cell<Option<u64>>,
}

impl ObjectContent {
    /// The object whose storage this returns.
    pub fn new(storage: impl Fn() -> Option<Rc<dyn ManagedStorage>> + 'static) -> Self {
        Self {
            storage: Box::new(storage),
            seen: Cell::new(None),
        }
    }

    fn fields(&self, of: impl Fn(&dyn ManagedStorage) -> Vec<Rc<Ref>>) -> Vec<Rc<Ref>> {
        (self.storage)().map_or_else(Vec::new, |storage| of(&*storage))
    }
}

impl Content for ObjectContent {
    fn has_changed(&self, flags: KeyFlags) -> bool {
        let Some(storage) = (self.storage)() else {
            return false;
        };
        for field in storage.non_lazy_fields() {
            field.update();
        }
        let mut has_changed = false;
        if storage.has_dirty_sync_fields() {
            if flags.dest_sync {
                // What is dirty can wait for a long time while nobody watches. That is not news.
                let marks = storage.sync_mark_count();
                has_changed = self.seen.replace(marks) != marks || marks.is_none();
            } else {
                self.clear_sync_dirty();
            }
        }
        if storage.has_dirty_persisted_fields() {
            if flags.persisted {
                has_changed = true;
            } else {
                self.clear_persisted_dirty();
            }
        }
        has_changed
    }

    fn settle(&self) {
        // The marks of another object are not to be compared to those of the one before.
        self.seen.set(None);
    }

    fn read_persisted(&self) -> Value {
        let Some(storage) = (self.storage)() else {
            return Value::Null;
        };
        let fields = storage.persisted_fields();
        let saved = fields
            .iter()
            .map(|f| (f.persisted_key(), f.read_persisted()));
        Value::Object(saved.collect::<Map<_, _>>())
    }

    fn write_persisted(&self, payload: &Value) -> bool {
        let (Some(storage), Some(saved)) = ((self.storage)(), payload.as_object()) else {
            return false;
        };
        let mut is_read = true;
        for field in storage.persisted_fields() {
            if let Some(payload) = saved.get(&field.persisted_key()) {
                is_read &= field.write_persisted(payload);
            }
        }
        is_read
    }

    fn read_initial_sync(&self) -> Value {
        match (self.storage)() {
            Some(storage) => {
                let fields = storage.sync_fields();
                fields
                    .iter()
                    .map(|field| field.read_initial_sync())
                    .collect()
            }
            None => Value::Null,
        }
    }

    fn write_initial_sync(&self, payload: &Value) -> bool {
        let fields = self.fields(|storage| storage.sync_fields());
        let Some(payloads) = payload.as_array().filter(|p| p.len() == fields.len()) else {
            return false;
        };
        let pairs = fields.iter().zip(payloads);
        pairs.fold(true, |is_read, (field, payload)| {
            field.write_initial_sync(payload) && is_read
        })
    }

    fn read_sync_to_stream(&self, writer: &mut Writer) {
        let fields = self.fields(|storage| storage.sync_fields());
        let mut changed = BitSet::new();
        for (i, field) in fields.iter().enumerate() {
            if field.is_sync_dirty() {
                changed.set(i);
            }
        }
        writer.write_bytes(&changed.to_bytes());
        for i in changed.iter_ones() {
            fields[i].read_sync_to_stream(writer);
        }
    }

    fn write_sync_from_stream(&self, reader: &mut Reader<'_>) -> bool {
        let changed = BitSet::from_bytes(&reader.read_bytes());
        if reader.has_failed() {
            return false;
        }
        match (self.storage)() {
            Some(storage) => apply_changes(&*storage, &changed, reader),
            None if changed.is_empty() => true,
            None => {
                // Only its fields could tell where it ends, so nothing after it can be read either.
                reader.fail();
                false
            }
        }
    }

    fn clear_sync_dirty(&self) {
        let fields = self.fields(|storage| storage.sync_fields());
        fields.iter().for_each(|field| field.clear_sync_dirty());
    }

    fn clear_persisted_dirty(&self) {
        let fields = self.fields(|storage| storage.persisted_fields());
        fields
            .iter()
            .for_each(|field| field.clear_persisted_dirty());
    }
}

/// `IRef<TYPE>` and `Ref<TYPE>` — see [the module](self).
pub struct Ref {
    name: String,
    flags: KeyFlags,
    persistent_key: Option<String>,
    persisted_prefix: RefCell<Option<String>>,
    content: Box<dyn Content>,
    managed: Option<ManagedVar>,
    /// `oldUid`.
    old_uid: RefCell<Value>,
    condition: Option<Box<dyn Fn() -> bool>>,
    is_sync_dirty: Cell<bool>,
    is_persisted_dirty: Cell<bool>,
    /// `heldBackChange` — a change to sync once the condition allows it.
    is_held_back: Cell<bool>,
    on_sync: RefCell<Option<MarkListener>>,
    on_persisted: RefCell<Option<MarkListener>>,
}

impl Ref {
    /// A ref to `content`. Nothing is dirty.
    pub fn new(name: impl Into<String>, flags: KeyFlags, content: impl Content + 'static) -> Self {
        Self {
            name: name.into(),
            flags,
            persistent_key: None,
            persisted_prefix: RefCell::default(),
            content: Box::new(content),
            managed: None,
            old_uid: RefCell::default(),
            condition: None,
            is_sync_dirty: Cell::default(),
            is_persisted_dirty: Cell::default(),
            is_held_back: Cell::default(),
            on_sync: RefCell::default(),
            on_persisted: RefCell::default(),
        }
    }

    /// `ManagedKey.setPersistentKey`.
    pub fn with_persistent_key(mut self, key: Option<String>) -> Self {
        self.persistent_key = key;
        self
    }

    /// `setConditionalSynced` — whether a change is to be synced now.
    pub fn with_condition(mut self, should_sync: impl Fn() -> bool + 'static) -> Self {
        self.condition = Some(Box::new(should_sync));
        self
    }

    /// `ReadOnlyVar.of(var, managedVar)`.
    pub(super) fn with_managed(mut self, managed: ManagedVar) -> Self {
        self.old_uid = RefCell::new((managed.uid)());
        self.managed = Some(managed);
        self
    }

    /// `getKey().getName()`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// `getKey()`, as far as its annotations go.
    pub fn flags(&self) -> KeyFlags {
        self.flags
    }

    /// `getPersistedKey` — what it is saved under. The key it was given, or else its name, and the
    /// prefix and a dot before that.
    pub fn persisted_key(&self) -> String {
        let key = self.persistent_key.as_deref().filter(|key| !key.is_empty());
        let key = key.unwrap_or(&self.name);
        match self.persisted_prefix.borrow().as_deref() {
            None | Some("") => key.to_owned(),
            Some(prefix) => format!("{prefix}.{key}"),
        }
    }

    /// `setPersistedPrefixName` — for a holder of several objects that have fields of the same name.
    pub fn set_persisted_prefix(&self, prefix: Option<String>) {
        self.persisted_prefix.replace(prefix);
    }

    /// `setOnSyncListener`.
    pub fn set_on_sync_listener(&self, listener: Option<MarkListener>) {
        self.on_sync.replace(listener);
    }

    /// `setOnPersistedListener`.
    pub fn set_on_persisted_listener(&self, listener: Option<MarkListener>) {
        self.on_persisted.replace(listener);
    }

    /// `isSyncDirty`.
    pub fn is_sync_dirty(&self) -> bool {
        self.is_sync_dirty.get()
    }

    /// `isPersistedDirty`.
    pub fn is_persisted_dirty(&self) -> bool {
        self.is_persisted_dirty.get()
    }

    /// `clearSyncDirty` — it was synced as it is now, and with it whatever was held back.
    pub fn clear_sync_dirty(&self) {
        self.content.clear_sync_dirty();
        self.is_sync_dirty.set(false);
        self.is_held_back.set(false);
        if self.flags.dest_sync {
            self.tell(&self.on_sync, false);
        }
    }

    /// `clearPersistedDirty` — it was saved as it is now.
    pub fn clear_persisted_dirty(&self) {
        self.content.clear_persisted_dirty();
        self.is_persisted_dirty.set(false);
        if self.flags.persisted {
            self.tell(&self.on_persisted, false);
        }
    }

    /// Nobody has it yet, so all of it has to be synced and saved, whatever its condition says. Nobody is
    /// told: this is `markAsDirty` in `getFieldRefs`, before there is a listener or a condition.
    pub(super) fn mark_as_new(&self) {
        self.is_sync_dirty.set(self.flags.dest_sync);
        self.is_persisted_dirty.set(self.flags.persisted);
    }

    /// `markAsDirty` — it changed. Only the marks its flags ask for are set.
    pub fn mark_as_dirty(&self) {
        if self.flags.dest_sync {
            if !self.flags.lazy && !self.should_sync() {
                self.is_held_back.set(true);
            } else {
                self.mark_sync_dirty();
            }
        }
        if self.flags.persisted {
            self.is_persisted_dirty.set(true);
            self.tell(&self.on_persisted, true);
        }
    }

    fn mark_sync_dirty(&self) {
        self.is_sync_dirty.set(true);
        self.tell(&self.on_sync, true);
    }

    fn tell(&self, listener: &RefCell<Option<MarkListener>>, is_dirty: bool) {
        // Not while it is borrowed: what it does with the ref is its business.
        let listener = listener.borrow().clone();
        if let Some(listener) = listener {
            listener(self, is_dirty);
        }
    }

    /// `!isHeldBack`.
    fn should_sync(&self) -> bool {
        self.condition
            .as_ref()
            .is_none_or(|should_sync| should_sync())
    }

    /// `update` — looks whether it changed, and marks it if so.
    pub fn update(&self) {
        let should_sync = self.should_sync();
        if should_sync && self.is_held_back.replace(false) {
            self.mark_sync_dirty();
        }
        // While it is held back it is not looked at but for saving it. The change is still there later.
        if (should_sync || self.flags.persisted) && self.has_changed() {
            self.mark_as_dirty();
        }
    }

    /// `readOnlyManagedUpdate`, for a ref that is one.
    fn has_changed(&self) -> bool {
        let Some(managed) = &self.managed else {
            return self.content.has_changed(self.flags);
        };
        let uid = (managed.uid)();
        if *self.old_uid.borrow() != uid {
            self.old_uid.replace(uid);
            self.content.settle();
            return true;
        }
        match &managed.is_dirty {
            _ if uid.is_null() => false,
            Some(is_dirty) => is_dirty(),
            None => self.content.has_changed(self.flags),
        }
    }

    /// `readPersisted`.
    pub fn read_persisted(&self) -> Value {
        self.read(|content| content.read_persisted())
    }

    /// `writePersisted`. False when `payload`, or some of it, is not something the field can hold. An
    /// object keeps those of its fields as they were, and a list or a map is [without](decode) those parts.
    ///
    /// This does not mark it. The next [`update`](Self::update) notices, as it does whatever else
    /// writes to the field.
    pub fn write_persisted(&self, payload: &Value) -> bool {
        self.write(payload, |content, payload| content.write_persisted(payload))
    }

    /// `readInitialSync`.
    pub fn read_initial_sync(&self) -> Value {
        self.read(|content| content.read_initial_sync())
    }

    /// `writeInitialSync`. False as for [`write_persisted`](Self::write_persisted).
    pub fn write_initial_sync(&self, payload: &Value) -> bool {
        self.write(payload, |content, payload| {
            content.write_initial_sync(payload)
        })
    }

    /// `readRaw`, for whoever wants to know what a sync did to it: as it is synced, but without a uid
    /// around it.
    pub fn read_value(&self) -> Value {
        let managed = self.managed.as_ref();
        if managed.is_some_and(|managed| (managed.uid)().is_null()) {
            return Value::Null;
        }
        self.content.read_initial_sync()
    }

    /// With the uid around it, if it has one.
    fn read(&self, read: impl Fn(&dyn Content) -> Value) -> Value {
        match self.managed.as_ref().map(|managed| (managed.uid)()) {
            None => read(&*self.content),
            Some(Value::Null) => Value::Null,
            Some(uid) => json!({"uid": uid, "payload": read(&*self.content)}),
        }
    }

    fn write(&self, payload: &Value, write: impl Fn(&dyn Content, &Value) -> bool) -> bool {
        let Some(managed) = &self.managed else {
            return write(&*self.content, payload);
        };
        if is_empty_or_string_null(payload) {
            managed.ensure(&Value::Null);
            return true;
        }
        let Some(uid) = payload.get("uid").filter(|uid| !uid.is_null()) else {
            return false;
        };
        managed.ensure(uid);
        write(
            &*self.content,
            payload.get("payload").unwrap_or(&Value::Null),
        )
    }

    /// `readSyncToStream`.
    pub fn read_sync_to_stream(&self, writer: &mut Writer) {
        if let Some(managed) = &self.managed {
            let uid = (managed.uid)();
            writer.write_value(&uid);
            if uid.is_null() {
                return;
            }
        }
        self.content.read_sync_to_stream(writer);
    }

    /// `writeSyncFromStream`. False as for [`write_persisted`](Self::write_persisted).
    pub fn write_sync_from_stream(&self, reader: &mut Reader<'_>) -> bool {
        if let Some(managed) = &self.managed {
            let uid = reader.read_value();
            if reader.has_failed() {
                return false;
            }
            managed.ensure(&uid);
            if uid.is_null() {
                return true;
            }
        }
        self.content.write_sync_from_stream(reader)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncdata::mark::ClosureMark;

    const SYNCED: KeyFlags = KeyFlags {
        dest_sync: true,
        persisted: false,
        drop_saved: false,
        lazy: false,
        rerender: false,
    };
    const SAVED: KeyFlags = KeyFlags {
        dest_sync: false,
        persisted: true,
        ..SYNCED
    };
    const BOTH: KeyFlags = KeyFlags {
        persisted: true,
        ..SYNCED
    };

    fn content<T: Clone + Serialize + DeserializeOwned + 'static>(
        cell: &Rc<RefCell<T>>,
        accessor: &Accessor<T>,
    ) -> FieldContent<T> {
        let (read, write) = (Rc::clone(cell), Rc::clone(cell));
        let set = move |value| {
            write.replace(value);
        };
        FieldContent::new(
            Var::field(move || read.borrow().clone(), Some(set)),
            accessor,
        )
    }

    fn field<T: Clone + Serialize + DeserializeOwned + 'static>(
        value: T,
        flags: KeyFlags,
    ) -> (Rc<RefCell<T>>, Ref) {
        let cell = Rc::new(RefCell::new(value));
        let content = content(&cell, &Accessor::unique());
        (cell, Ref::new("field", flags, content))
    }

    fn marks(field: &Ref) -> (bool, bool) {
        (field.is_sync_dirty(), field.is_persisted_dirty())
    }

    #[test]
    fn only_a_change_makes_it_dirty() {
        let (cell, field) = field(5, BOTH);
        field.update();
        assert_eq!(marks(&field), (false, false), "it is as it was");
        cell.replace(5);
        field.update();
        assert_eq!(marks(&field), (false, false), "it was set to what it was");
        cell.replace(6);
        assert_eq!(marks(&field), (false, false), "nobody looked");
        field.update();
        assert_eq!(marks(&field), (true, true));

        field.clear_sync_dirty();
        assert_eq!(marks(&field), (false, true));
        field.clear_persisted_dirty();
        field.update();
        assert_eq!(marks(&field), (false, false), "it did not change since");
    }

    #[test]
    fn a_change_inside_a_value_is_one() {
        let (cell, field) = field(vec![1.5, 2.5], SYNCED);
        cell.borrow_mut()[1] = f64::NAN;
        field.update();
        assert!(field.is_sync_dirty());
        field.clear_sync_dirty();
        field.update();
        assert!(!field.is_sync_dirty(), "a NaN is not a change every time");
    }

    #[test]
    fn a_mark_function_decides_what_a_change_is() {
        let parity = ClosureMark::new(
            |v: &i32| json!(v % 2),
            |mark: &Value, v: &i32| *mark == json!(v % 2),
        );
        let cell = Rc::new(RefCell::new(1));
        let content = content(&cell, &Accessor::marked(Rc::new(parity)));
        let field = Ref::new("field", SYNCED, content);
        cell.replace(3);
        field.update();
        assert!(!field.is_sync_dirty());
        cell.replace(4);
        field.update();
        assert!(field.is_sync_dirty());
    }

    #[test]
    fn only_the_marks_that_were_asked_for_are_set() {
        for (flags, expected) in [
            (SYNCED, (true, false)),
            (SAVED, (false, true)),
            (KeyFlags::default(), (false, false)),
        ] {
            let (_, field) = field(0, flags);
            field.mark_as_dirty();
            assert_eq!(marks(&field), expected);
        }
    }

    /// With a condition that is what the cell says.
    fn conditional(flags: KeyFlags) -> (Rc<RefCell<i32>>, Rc<Cell<bool>>, Ref) {
        let should_sync = Rc::new(Cell::new(true));
        let (cell, field) = field(0, flags);
        let asked = Rc::clone(&should_sync);
        (cell, should_sync, field.with_condition(move || asked.get()))
    }

    #[test]
    fn a_change_is_held_back_until_the_condition_holds() {
        let (cell, should_sync, field) = conditional(BOTH);
        cell.replace(1);
        field.update();
        assert_eq!(marks(&field), (true, true), "it holds");
        field.clear_sync_dirty();
        field.clear_persisted_dirty();

        should_sync.set(false);
        cell.replace(2);
        field.update();
        assert_eq!(marks(&field), (false, true), "it is saved regardless");
        field.update();
        assert!(!field.is_sync_dirty());
        should_sync.set(true);
        field.update();
        assert!(field.is_sync_dirty());

        // A sync in between that takes everything takes this as well.
        field.clear_sync_dirty();
        should_sync.set(false);
        field.mark_as_dirty();
        field.clear_sync_dirty();
        should_sync.set(true);
        field.update();
        assert!(!field.is_sync_dirty());
    }

    #[test]
    fn a_change_held_back_from_a_field_that_is_not_saved_is_found_later() {
        let (cell, should_sync, field) = conditional(SYNCED);
        should_sync.set(false);
        cell.replace(1);
        field.update();
        assert!(!field.is_sync_dirty());
        should_sync.set(true);
        field.update();
        assert!(field.is_sync_dirty());
    }

    #[test]
    fn marking_a_lazy_field_does_not_ask_the_condition() {
        let (_, should_sync, field) = conditional(KeyFlags { lazy: true, ..BOTH });
        should_sync.set(false);
        field.mark_as_dirty();
        assert_eq!(marks(&field), (true, true));
    }

    #[test]
    fn whoever_listens_is_told_of_every_mark() {
        let heard = Rc::new(RefCell::new(Vec::new()));
        let hear = |what: &'static str| -> Option<MarkListener> {
            let heard = Rc::clone(&heard);
            Some(Rc::new(move |field, is_dirty| {
                heard.borrow_mut().push((what, is_dirty));
                // As `IManaged.onPersistedMarkChanged` does.
                if what == "saved" && is_dirty {
                    field.clear_persisted_dirty();
                }
            }))
        };
        let (_, field) = field(0, BOTH);
        field.set_on_sync_listener(hear("synced"));
        field.set_on_persisted_listener(hear("saved"));
        field.mark_as_dirty();
        field.clear_sync_dirty();
        let expected = [
            ("synced", true),
            ("saved", true),
            ("saved", false),
            ("synced", false),
        ];
        assert_eq!(*heard.borrow(), expected);
        assert_eq!(marks(&field), (false, false));
    }

    #[test]
    fn a_value_is_read_and_written_in_every_form() {
        let (cell, field) = field(Some(4), BOTH);
        assert_eq!(field.read_persisted(), json!(4));
        assert_eq!(field.read_initial_sync(), json!(4));
        let mut writer = Writer::new();
        field.read_sync_to_stream(&mut writer);

        assert!(field.write_persisted(&json!(6)));
        assert_eq!(*cell.borrow(), Some(6));
        assert!(!field.write_persisted(&json!("text")));
        assert_eq!(*cell.borrow(), Some(6), "it is as it was");
        for null in [json!(null), json!("_NULL_")] {
            cell.replace(Some(1));
            assert!(field.write_initial_sync(&null));
            assert_eq!(*cell.borrow(), None, "{null}");
        }
        assert!(field.write_sync_from_stream(&mut Reader::new(writer.as_bytes())));
        assert_eq!(*cell.borrow(), Some(4));
    }

    #[test]
    fn what_stands_for_a_null_in_a_save_is_a_text_in_a_stream() {
        let marker = json!("_NULL_");
        let streamed = |field: &Ref, value: &Value| {
            let mut writer = Writer::new();
            writer.write_value(value);
            field.write_sync_from_stream(&mut Reader::new(writer.as_bytes()))
        };
        let (cell, maybe) = field(Some("a".to_owned()), BOTH);
        assert!(streamed(&maybe, &marker));
        assert_eq!(cell.borrow().as_deref(), Some("_NULL_"));
        assert!(streamed(&maybe, &json!(null)));
        assert_eq!(*cell.borrow(), None);
        for write in [Ref::write_persisted, Ref::write_initial_sync] {
            cell.replace(Some("a".to_owned()));
            assert!(write(&maybe, &marker));
            assert_eq!(*cell.borrow(), None);
        }

        // One that is never null has it as well, or keeps what it has.
        let (cell, text) = field("a".to_owned(), BOTH);
        assert!(!text.write_persisted(&marker));
        assert_eq!(*cell.borrow(), "a");
        assert!(streamed(&text, &marker));
        assert_eq!(*cell.borrow(), "_NULL_");
    }

    #[test]
    fn an_infinite_value_is_synced_and_saved() {
        let (cell, field) = field(f32::INFINITY, BOTH);
        let saved = field.read_persisted();
        let mut writer = Writer::new();
        field.read_sync_to_stream(&mut writer);
        cell.replace(0.0);
        assert!(field.write_persisted(&saved));
        assert_eq!(*cell.borrow(), f32::INFINITY);
        cell.replace(0.0);
        assert!(field.write_sync_from_stream(&mut Reader::new(writer.as_bytes())));
        assert_eq!(*cell.borrow(), f32::INFINITY);
    }

    #[test]
    fn it_is_saved_under_its_key_with_the_prefix_before_it() {
        let named = |key: Option<&str>| {
            let field = field(0, SAVED).1;
            field.with_persistent_key(key.map(str::to_owned))
        };
        assert_eq!(named(None).persisted_key(), "field");
        assert_eq!(named(Some("")).persisted_key(), "field");
        let field = named(Some("key"));
        assert_eq!(field.persisted_key(), "key");
        field.set_persisted_prefix(Some("first".into()));
        assert_eq!(field.persisted_key(), "first.key");
        field.set_persisted_prefix(Some(String::new()));
        assert_eq!(field.persisted_key(), "key");
    }
}
