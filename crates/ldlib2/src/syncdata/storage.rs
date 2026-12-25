//! `com.lowdragmc.lowdraglib2.syncdata.storage` — the refs of one object, and what is dirty among them.
//!
//! [`ManagedStorage`] is `IManagedStorage`. [`FieldManagedStorage`] is the one that has fields, and
//! [`MultiManagedStorage`] is several objects as one.
//!
//! # What is told to whom
//!
//! A ref tells its storage when it is marked, and when the mark is cleared. The storage keeps a bit for
//! each, so asking whether anything is dirty is cheap. Nothing else writes to them, so they cannot be
//! out of step with the refs. The owner is told next: `IManaged.onSyncMarkChanged` and
//! `onPersistedMarkChanged` are [closures](FieldManagedStorage::on_sync_mark_changed) here, because an
//! owner that has the storage in it cannot be in the storage as well.
//!
//! `ReentrantLock`, `volatile` and `requireInit` are gone. This library has no game thread, and a
//! storage is made of refs that are there.

use crate::syncdata::bitset::BitSet;
use crate::syncdata::field::FieldRefs;
use crate::syncdata::r#ref::{MarkListener, Ref};
use crate::syncdata::rpc::BoundRpc;
use crate::syncdata::subscription::Subscription;
use crate::syncdata::wire::Reader;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// `IFieldUpdateListener` — a sync wrote a field. Given its name, its old value and its new one, each as
/// [`Ref::read_value`] has it.
///
/// Java's is called before, with the old value, and returns what is called after, with the new one.
/// This is called after, with both.
pub type FieldUpdateListener = Rc<dyn Fn(&str, &Value, &Value)>;

/// `IManagedStorage`.
pub trait ManagedStorage {
    /// `getSyncFields` — the `@DescSynced` ones. A sync names them by their place in here.
    fn sync_fields(&self) -> Vec<Rc<Ref>>;

    /// `getPersistedFields` — the `@Persisted` ones.
    fn persisted_fields(&self) -> Vec<Rc<Ref>>;

    /// `getNonLazyFields` — the ones without `@LazyManaged`.
    fn non_lazy_fields(&self) -> Vec<Rc<Ref>>;

    /// `getFieldByKey` — by its name. The first of them, if there are several.
    fn find(&self, name: &str) -> Option<Rc<Ref>>;

    /// `hasDirtySyncFields` — whether a field was marked since it was last synced. That a new field is
    /// dirty does not count: whoever sees the holder is given all of it.
    fn has_dirty_sync_fields(&self) -> bool;

    /// `hasDirtyPersistedFields`, likewise.
    fn has_dirty_persisted_fields(&self) -> bool;

    /// `getManaged`, as far as that is for calling their methods: those of each object in here.
    fn rpc_methods(&self) -> Vec<Rc<[BoundRpc]>>;

    /// `hasSyncListener`.
    fn has_sync_listener(&self, field: &Ref) -> bool;

    /// `notifyFieldUpdate` — tells the listeners of `field`, and returns how many there were.
    fn notify_field_update(&self, field: &Ref, old: &Value, new: &Value) -> usize;

    /// `getSyncMarkCount` — how many times a field was marked to be synced, to tell a change from one
    /// that has been waiting. `None` when nobody counts, and then any look may find a new one.
    fn sync_mark_count(&self) -> Option<u64> {
        None
    }

    /// `markDirty` — says that a field changed, which is how a lazy one ever does. False when there is
    /// none of that name.
    fn mark_dirty(&self, name: &str) -> bool {
        let field = self.find(name);
        field.map(|field| field.mark_as_dirty()).is_some()
    }

    /// `markAllDirty` — of the fields that are synced.
    fn mark_all_dirty(&self) {
        let fields = self.sync_fields();
        fields.iter().for_each(|field| field.mark_as_dirty());
    }
}

/// Reads the fields that `changed` names from `reader`, and tells their listeners. This is what
/// `handleSyncPacket` and `IManagedReadOnlyRef.writeReadOnlySyncFromStream` both do.
///
/// False when something could not be read. A field that was for stays as it is, and if it was `reader`
/// that [failed](Reader::has_failed), so do all after it.
pub(super) fn apply_changes(
    storage: &dyn ManagedStorage,
    changed: &BitSet,
    reader: &mut Reader<'_>,
) -> bool {
    let mut is_read = true;
    for (i, field) in storage.sync_fields().iter().enumerate() {
        if !changed.get(i) {
            continue;
        }
        if storage.has_sync_listener(field) {
            let old = field.read_value();
            let is_written = field.write_sync_from_stream(reader);
            let new = field.read_value();
            // An object may have been written in part.
            if is_written || old != new {
                storage.notify_field_update(field, &old, &new);
            }
            is_read &= is_written;
        } else {
            is_read &= field.write_sync_from_stream(reader);
        }
        if reader.has_failed() {
            return false;
        }
    }
    is_read
}

/// One kind of mark: which of the fields have it, and who else wants to know.
#[derive(Default)]
struct Marks {
    /// `dirtySyncFields` or `dirtyPersistedFields`, by the place among the fields of that kind.
    dirty: RefCell<BitSet>,
    /// `syncMarks`.
    count: Cell<u64>,
    /// `IManaged.onSyncMarkChanged` or `onPersistedMarkChanged`.
    owner: RefCell<Option<MarkListener>>,
}

impl Marks {
    /// What the `i`th of the fields is to tell.
    fn listener(self: &Rc<Self>, i: usize) -> Option<MarkListener> {
        let marks = Rc::clone(self);
        Some(Rc::new(move |field, is_dirty| {
            if is_dirty {
                marks.count.set(marks.count.get() + 1);
                marks.dirty.borrow_mut().set(i);
            } else {
                marks.dirty.borrow_mut().clear(i);
            }
            let owner = marks.owner.borrow().clone();
            if let Some(owner) = owner {
                owner(field, is_dirty);
            }
        }))
    }

    fn has_any(&self) -> bool {
        !self.dirty.borrow().is_empty()
    }
}

/// `FieldUpdateSubscription`.
struct Listener {
    id: u64,
    /// The ref and not its name, which a field of the parent can have as well.
    field: Rc<Ref>,
    listener: FieldUpdateListener,
}

/// `FieldManagedStorage` — the fields of one object.
pub struct FieldManagedStorage {
    synced: Vec<Rc<Ref>>,
    persisted: Vec<Rc<Ref>>,
    refs: Vec<Rc<Ref>>,
    rpc_methods: Rc<[BoundRpc]>,
    sync_marks: Rc<Marks>,
    persisted_marks: Rc<Marks>,
    listeners: Rc<RefCell<Vec<Listener>>>,
    next_listener: Cell<u64>,
}

impl FieldManagedStorage {
    /// `new FieldManagedStorage(owner)` and `requireInit` — of what
    /// [`FieldHolder::create_refs`](crate::syncdata::FieldHolder::create_refs) made for the owner.
    pub fn new(made: FieldRefs) -> Self {
        let all = |is_one: fn(&Ref) -> bool| {
            let fields = made.refs.iter().filter(|field| is_one(field));
            fields.cloned().collect::<Vec<_>>()
        };
        let storage = Self {
            synced: all(|field| field.flags().dest_sync),
            persisted: all(|field| field.flags().persisted),
            refs: made.refs,
            rpc_methods: made.rpc_methods.into(),
            sync_marks: Rc::default(),
            persisted_marks: Rc::default(),
            listeners: Rc::default(),
            next_listener: Cell::default(),
        };
        for (i, field) in storage.synced.iter().enumerate() {
            field.set_on_sync_listener(storage.sync_marks.listener(i));
        }
        for (i, field) in storage.persisted.iter().enumerate() {
            field.set_on_persisted_listener(storage.persisted_marks.listener(i));
        }
        for (field, listener) in made.listeners {
            storage.listen(&field, listener);
        }
        storage
    }

    /// Every ref, in the order of the keys.
    pub fn refs(&self) -> &[Rc<Ref>] {
        &self.refs
    }

    /// `IManaged.onSyncMarkChanged` — told when a field was marked to be synced, or that was undone.
    pub fn on_sync_mark_changed(&self, listener: impl Fn(&Ref, bool) + 'static) {
        self.sync_marks.owner.replace(Some(Rc::new(listener)));
    }

    /// `IManaged.onPersistedMarkChanged`, in place of [`notify_persistence`](Self::notify_persistence).
    pub fn on_persisted_mark_changed(&self, listener: impl Fn(&Ref, bool) + 'static) {
        self.persisted_marks.owner.replace(Some(Rc::new(listener)));
    }

    /// `IManaged.notifyPersistence` — `notify` is called when something changed that has to be saved,
    /// and is taken to see to it: the mark is cleared at once.
    ///
    /// Without either, the marks stay until somebody saves and clears them.
    pub fn notify_persistence(&self, notify: impl Fn() + 'static) {
        self.on_persisted_mark_changed(move |field, is_dirty| {
            if is_dirty {
                notify();
                field.clear_persisted_dirty();
            }
        });
    }

    pub(super) fn listen(&self, field: &Rc<Ref>, listener: FieldUpdateListener) -> u64 {
        let id = self.next_listener.get();
        self.next_listener.set(id + 1);
        self.listeners.borrow_mut().push(Listener {
            id,
            field: Rc::clone(field),
            listener,
        });
        id
    }

    /// `addSyncUpdateListener` — `None` when there is no such field, where Java throws.
    pub fn add_sync_update_listener(
        &self,
        field: &str,
        listener: FieldUpdateListener,
    ) -> Option<Subscription> {
        let id = self.listen(&self.find(field)?, listener);
        let listeners = Rc::downgrade(&self.listeners);
        Some(Subscription::new(move || {
            if let Some(listeners) = listeners.upgrade() {
                listeners.borrow_mut().retain(|known| known.id != id);
            }
        }))
    }

    /// `removeAllSyncUpdateListener`.
    pub fn remove_all_sync_update_listeners(&self, field: &str) {
        let is_other = |l: &Listener| l.field.name() != field;
        self.listeners.borrow_mut().retain(is_other);
    }

    fn listeners_of(&self, field: &Ref) -> Vec<FieldUpdateListener> {
        let listeners = self.listeners.borrow();
        let listeners = listeners.iter().filter(|l| std::ptr::eq(&*l.field, field));
        listeners.map(|l| Rc::clone(&l.listener)).collect()
    }
}

impl ManagedStorage for FieldManagedStorage {
    fn sync_fields(&self) -> Vec<Rc<Ref>> {
        self.synced.clone()
    }

    fn persisted_fields(&self) -> Vec<Rc<Ref>> {
        self.persisted.clone()
    }

    fn non_lazy_fields(&self) -> Vec<Rc<Ref>> {
        let fields = self.refs.iter().filter(|field| !field.flags().lazy);
        fields.cloned().collect()
    }

    fn find(&self, name: &str) -> Option<Rc<Ref>> {
        self.refs.iter().find(|field| field.name() == name).cloned()
    }

    fn has_dirty_sync_fields(&self) -> bool {
        self.sync_marks.has_any()
    }

    fn has_dirty_persisted_fields(&self) -> bool {
        self.persisted_marks.has_any()
    }

    fn rpc_methods(&self) -> Vec<Rc<[BoundRpc]>> {
        vec![Rc::clone(&self.rpc_methods)]
    }

    fn has_sync_listener(&self, field: &Ref) -> bool {
        !self.listeners_of(field).is_empty()
    }

    fn notify_field_update(&self, field: &Ref, old: &Value, new: &Value) -> usize {
        // A copy, so that a listener may add another or take itself away.
        let listeners = self.listeners_of(field);
        for listener in &listeners {
            listener(field.name(), old, new);
        }
        listeners.len()
    }

    fn sync_mark_count(&self) -> Option<u64> {
        Some(self.sync_marks.count.get())
    }
}

/// `MultiManagedStorage` — several objects as one, such as a machine and its covers.
///
/// Java caches the five lists it puts together, and clears them whenever something is attached or
/// detached. Putting them together is all that a cache would save, so there is none, and no flag to say
/// whether it is still good.
///
/// Java throws when a listener is added here, as nobody could tell for which of the objects it is. It is
/// added to the storage of that object.
#[derive(Default)]
pub struct MultiManagedStorage {
    storages: RefCell<Vec<Rc<dyn ManagedStorage>>>,
}

impl MultiManagedStorage {
    /// Without any object.
    pub fn new() -> Self {
        Self::default()
    }

    /// `attach`.
    pub fn attach(&self, storage: Rc<dyn ManagedStorage>) {
        self.storages.borrow_mut().push(storage);
    }

    /// `detach`. False when it was not attached.
    pub fn detach(&self, storage: &Rc<dyn ManagedStorage>) -> bool {
        let mut storages = self.storages.borrow_mut();
        let is_it = |known: &Rc<_>| std::ptr::addr_eq(Rc::as_ptr(known), Rc::as_ptr(storage));
        let found = storages.iter().position(is_it);
        found.map(|i| storages.remove(i)).is_some()
    }

    /// How many are attached.
    pub fn len(&self) -> usize {
        self.storages.borrow().len()
    }

    /// Whether none is.
    pub fn is_empty(&self) -> bool {
        self.storages.borrow().is_empty()
    }

    fn storages(&self) -> Vec<Rc<dyn ManagedStorage>> {
        self.storages.borrow().clone()
    }

    fn all<T>(&self, of: impl Fn(&dyn ManagedStorage) -> Vec<T>) -> Vec<T> {
        let storages = self.storages();
        storages.iter().flat_map(|storage| of(&**storage)).collect()
    }

    fn any(&self, is_one: impl Fn(&dyn ManagedStorage) -> bool) -> bool {
        self.storages().iter().any(|storage| is_one(&**storage))
    }
}

impl ManagedStorage for MultiManagedStorage {
    fn sync_fields(&self) -> Vec<Rc<Ref>> {
        self.all(|storage| storage.sync_fields())
    }

    fn persisted_fields(&self) -> Vec<Rc<Ref>> {
        self.all(|storage| storage.persisted_fields())
    }

    fn non_lazy_fields(&self) -> Vec<Rc<Ref>> {
        self.all(|storage| storage.non_lazy_fields())
    }

    fn find(&self, name: &str) -> Option<Rc<Ref>> {
        self.storages()
            .iter()
            .find_map(|storage| storage.find(name))
    }

    fn has_dirty_sync_fields(&self) -> bool {
        self.any(|storage| storage.has_dirty_sync_fields())
    }

    fn has_dirty_persisted_fields(&self) -> bool {
        self.any(|storage| storage.has_dirty_persisted_fields())
    }

    fn rpc_methods(&self) -> Vec<Rc<[BoundRpc]>> {
        self.all(|storage| storage.rpc_methods())
    }

    fn has_sync_listener(&self, field: &Ref) -> bool {
        self.any(|storage| storage.has_sync_listener(field))
    }

    fn notify_field_update(&self, field: &Ref, old: &Value, new: &Value) -> usize {
        let storages = self.storages();
        let told = storages
            .iter()
            .map(|s| s.notify_field_update(field, old, new));
        told.sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncdata::accessor::Accessor;
    use crate::syncdata::field::{FieldHolder, KeyFlags, ManagedKey, ManagedObjectKey};
    use crate::syncdata::var::ReadOnlyManaged;
    use crate::syncdata::wire::Writer;
    use serde_json::json;

    #[derive(Default)]
    struct Holder {
        count: i32,
        label: String,
        slow: i32,
    }

    type Shared<H> = Rc<RefCell<H>>;

    /// `count` is synced and saved, `label` is saved, and `slow` is synced and lazy.
    fn storage() -> (Shared<Holder>, Rc<FieldManagedStorage>) {
        let mut fields = FieldHolder::new("Holder");
        let count = ManagedKey::new(
            "count",
            |h: &Shared<Holder>| h.borrow().count,
            Some(|h: &Shared<Holder>, v| h.borrow_mut().count = v),
            Accessor::unique(),
        );
        fields.push(Rc::new(count.dest_sync().persisted()));
        let label = ManagedKey::new(
            "label",
            |h: &Shared<Holder>| h.borrow().label.clone(),
            Some(|h: &Shared<Holder>, v| h.borrow_mut().label = v),
            Accessor::unique(),
        );
        fields.push(Rc::new(label.persisted()));
        let slow = ManagedKey::new(
            "slow",
            |h: &Shared<Holder>| h.borrow().slow,
            Some(|h: &Shared<Holder>, v| h.borrow_mut().slow = v),
            Accessor::unique(),
        );
        fields.push(Rc::new(slow.dest_sync().lazy()));
        let holder = Shared::default();
        let storage = FieldManagedStorage::new(fields.create_refs(&holder));
        (holder, Rc::new(storage))
    }

    fn names(fields: Vec<Rc<Ref>>) -> Vec<String> {
        fields.iter().map(|field| field.name().to_owned()).collect()
    }

    fn update(storage: &dyn ManagedStorage) {
        storage.non_lazy_fields().iter().for_each(|f| f.update());
    }

    fn dirty(storage: &dyn ManagedStorage) -> (bool, bool) {
        let synced = storage.has_dirty_sync_fields();
        (synced, storage.has_dirty_persisted_fields())
    }

    #[test]
    fn fields_are_sorted_by_their_flags() {
        let (_, storage) = storage();
        assert_eq!(names(storage.sync_fields()), ["count", "slow"]);
        assert_eq!(names(storage.persisted_fields()), ["count", "label"]);
        assert_eq!(names(storage.non_lazy_fields()), ["count", "label"]);
        assert!(storage.find("slow").is_some() && storage.find("nope").is_none());
    }

    #[test]
    fn what_is_dirty_is_what_the_refs_say() {
        let (holder, storage) = storage();
        assert_eq!(dirty(&*storage), (false, false), "being new is no change");
        update(&*storage);
        assert_eq!(dirty(&*storage), (false, false));

        holder.borrow_mut().label = "new".into();
        update(&*storage);
        assert_eq!(dirty(&*storage), (false, true), "a label is not synced");
        holder.borrow_mut().count = 1;
        update(&*storage);
        assert_eq!(dirty(&*storage), (true, true));

        // Whoever clears it, and from wherever.
        let count = storage.find("count").unwrap();
        count.clear_sync_dirty();
        count.clear_persisted_dirty();
        assert_eq!(dirty(&*storage), (false, true));
        storage.find("label").unwrap().clear_persisted_dirty();
        assert_eq!(dirty(&*storage), (false, false));
    }

    #[test]
    fn a_lazy_field_is_dirty_when_somebody_says_so() {
        let (holder, storage) = storage();
        holder.borrow_mut().slow = 5;
        update(&*storage);
        assert!(!storage.has_dirty_sync_fields());
        assert!(storage.mark_dirty("slow"));
        assert!(storage.has_dirty_sync_fields());
        assert!(!storage.mark_dirty("nope"));
    }

    #[test]
    fn every_mark_to_sync_is_counted() {
        let (_, storage) = storage();
        assert_eq!(storage.sync_mark_count(), Some(0));
        storage.mark_all_dirty();
        storage.mark_dirty("label");
        assert_eq!(storage.sync_mark_count(), Some(2), "a label is not synced");
        storage.find("count").unwrap().clear_sync_dirty();
        assert_eq!(storage.sync_mark_count(), Some(2));
    }

    #[test]
    fn the_owner_is_told_and_what_it_was_told_to_save_is_no_longer_dirty() {
        let (holder, storage) = storage();
        let heard = Shared::<Vec<String>>::default();
        let (synced, saved) = (Rc::clone(&heard), Rc::clone(&heard));
        storage.on_sync_mark_changed(move |field, is_dirty| {
            let entry = format!("{} {is_dirty}", field.name());
            synced.borrow_mut().push(entry);
        });
        storage.notify_persistence(move || saved.borrow_mut().push("save".into()));
        holder.borrow_mut().count = 1;
        update(&*storage);
        assert_eq!(*heard.borrow(), ["count true", "save"]);
        assert_eq!(dirty(&*storage), (true, false));
        storage.find("count").unwrap().clear_sync_dirty();
        assert_eq!(heard.borrow().last().unwrap(), "count false");
    }

    /// The bytes that set `count` to 7 and `slow` to 8, and which fields those are.
    fn update_of_both() -> (BitSet, Vec<u8>) {
        let mut writer = Writer::new();
        writer.write_value(&json!(7));
        writer.write_value(&json!(8));
        (BitSet::from_bytes(&[0b11]), writer.into_bytes())
    }

    #[test]
    fn a_listener_is_told_of_its_field_until_it_is_taken_away() {
        let (_, storage) = storage();
        let heard = Shared::<Vec<(String, Value, Value)>>::default();
        let listener = || -> FieldUpdateListener {
            let heard = Rc::clone(&heard);
            Rc::new(move |name, old, new| {
                let entry = (name.to_owned(), old.clone(), new.clone());
                heard.borrow_mut().push(entry);
            })
        };
        assert!(
            storage
                .add_sync_update_listener("nope", listener())
                .is_none()
        );
        let mut first = storage
            .add_sync_update_listener("count", listener())
            .unwrap();
        storage
            .add_sync_update_listener("count", listener())
            .unwrap();

        let (changed, bytes) = update_of_both();
        let apply = || apply_changes(&*storage, &changed, &mut Reader::new(&bytes));
        assert!(apply());
        let expected = ("count".to_owned(), json!(0), json!(7));
        assert_eq!(*heard.borrow(), [expected.clone(), expected]);

        first.unsubscribe();
        apply();
        assert_eq!(heard.borrow().len(), 3);
        storage.remove_all_sync_update_listeners("count");
        apply();
        assert_eq!(heard.borrow().len(), 3);
        assert!(!storage.has_sync_listener(&storage.find("count").unwrap()));
    }

    #[test]
    fn a_listener_of_a_field_that_is_made_first_is_given_its_value() {
        let heard = Shared::<Vec<(i32, i32)>>::default();
        let count = |h: &Shared<Holder>| h.borrow().count;
        let set = |h: &Shared<Holder>, v| h.borrow_mut().count = v;
        let managed = ReadOnlyManaged::new(|h: &Shared<Holder>| json!(h.borrow().label), |_, _| {});
        let (own, parents) = (Rc::clone(&heard), Rc::clone(&heard));
        let key = || ManagedKey::new("count", count, Some(set), Accessor::unique()).dest_sync();
        let first = key().read_only_managed(managed);
        let mut fields = FieldHolder::new("Holder");
        fields.push(Rc::new(
            first.on_update(move |_, old, new| own.borrow_mut().push((old, new))),
        ));
        // One of the same name, as a subclass can have.
        fields.push(Rc::new(key().on_update(move |_, old, new| {
            parents.borrow_mut().push((-old, -new));
        })));
        let storage = FieldManagedStorage::new(fields.create_refs(&Shared::default()));
        let mut writer = Writer::new();
        for value in [json!(""), json!(5), json!(6)] {
            writer.write_value(&value);
        }
        let both = BitSet::from_bytes(&[0b11]);
        assert!(apply_changes(
            &storage,
            &both,
            &mut Reader::new(writer.as_bytes())
        ));
        assert_eq!(*heard.borrow(), [(0, 5), (-5, -6)]);
    }

    #[test]
    fn a_listener_may_take_itself_away() {
        let (_, storage) = storage();
        let own = Shared::<Option<Subscription>>::default();
        let taken = Rc::clone(&own);
        let listener = move |_: &str, _: &Value, _: &Value| {
            if let Some(mut own) = taken.take() {
                own.unsubscribe();
            }
        };
        let subscription = storage.add_sync_update_listener("count", Rc::new(listener));
        own.replace(subscription);
        let count = storage.find("count").unwrap();
        let notify = || storage.notify_field_update(&count, &json!(0), &json!(1));
        assert_eq!((notify(), notify()), (1, 0));
    }

    #[test]
    fn a_sync_that_ends_early_leaves_the_rest_alone() {
        let (holder, storage) = storage();
        holder.borrow_mut().slow = 3;
        let (mut changed, bytes) = update_of_both();
        assert!(!apply_changes(
            &*storage,
            &changed,
            &mut Reader::new(&bytes[..2])
        ));
        assert_eq!((holder.borrow().count, holder.borrow().slow), (7, 3));

        // Fields that are not there are not read.
        changed.set(5000);
        assert!(apply_changes(&*storage, &changed, &mut Reader::new(&bytes)));
        assert_eq!(holder.borrow().slow, 8);
    }

    #[test]
    fn several_objects_are_one_after_another() {
        let ((first, a), (second, b)) = (storage(), storage());
        let multi = MultiManagedStorage::new();
        assert!(multi.is_empty() && multi.sync_fields().is_empty());
        assert_eq!(dirty(&multi), (false, false));
        assert_eq!(multi.sync_mark_count(), None);
        multi.attach(a.clone());
        multi.attach(b.clone());
        assert_eq!(
            names(multi.sync_fields()),
            ["count", "slow", "count", "slow"]
        );
        assert_eq!(
            (
                multi.persisted_fields().len(),
                multi.non_lazy_fields().len()
            ),
            (4, 4)
        );
        assert_eq!(multi.rpc_methods().len(), 2);

        second.borrow_mut().count = 1;
        update(&multi);
        assert_eq!(dirty(&multi), (true, true));
        assert_eq!((dirty(&*a), dirty(&*b)), ((false, false), (true, true)));

        // Both have a `count`, and the listener is for one of them.
        let heard = Rc::new(Cell::new(0));
        let hears = Rc::clone(&heard);
        let listener = Rc::new(move |_: &str, _: &Value, _: &Value| hears.set(hears.get() + 1));
        b.add_sync_update_listener("count", listener);
        let bytes = [json!(5), json!(6)]
            .iter()
            .fold(Writer::new(), |mut writer, value| {
                writer.write_value(value);
                writer
            });
        let both = BitSet::from_bytes(&[0b101]);
        assert!(apply_changes(
            &multi,
            &both,
            &mut Reader::new(bytes.as_bytes())
        ));
        assert_eq!((first.borrow().count, second.borrow().count), (5, 6));
        assert_eq!(heard.get(), 1);

        let b: Rc<dyn ManagedStorage> = b;
        assert!(multi.detach(&b) && !multi.detach(&b));
        assert_eq!((multi.len(), dirty(&multi)), (1, (false, false)));
    }

    /// Something with a [`Holder`] in it, or not.
    #[derive(Default)]
    struct Outer {
        inner: Option<(String, Shared<Holder>, Rc<FieldManagedStorage>)>,
    }

    impl Outer {
        fn put(outer: &Shared<Self>, kind: &Value) {
            let inner = kind.as_str().map(|kind| {
                let (holder, storage) = storage();
                (kind.to_owned(), holder, storage)
            });
            outer.borrow_mut().inner = inner;
        }

        fn inner(outer: &Shared<Self>) -> Shared<Holder> {
            Rc::clone(&outer.borrow().inner.as_ref().unwrap().1)
        }
    }

    fn outer(kind: &Value, flags: KeyFlags) -> (Shared<Outer>, FieldManagedStorage) {
        let holder = Shared::default();
        Outer::put(&holder, kind);
        let key = ManagedObjectKey::new("inner", flags, |outer: &Shared<Outer>| {
            let outer = outer.borrow();
            let storage = Rc::clone(&outer.inner.as_ref()?.2);
            Some(storage as Rc<dyn ManagedStorage>)
        });
        let kind = |outer: &Shared<Outer>| {
            let outer = outer.borrow();
            json!(outer.inner.as_ref().map(|inner| &inner.0))
        };
        let managed = ReadOnlyManaged::new(kind, Outer::put);
        let mut fields = FieldHolder::new("Outer");
        fields.push(Rc::new(key.read_only_managed(managed)));
        let storage = FieldManagedStorage::new(fields.create_refs(&holder));
        (holder, storage)
    }

    const BOTH: KeyFlags = KeyFlags {
        dest_sync: true,
        persisted: true,
        drop_saved: false,
        lazy: false,
        rerender: false,
    };

    /// Clears everything, as after a sync and a save.
    fn settle(storage: &dyn ManagedStorage) {
        for field in storage.sync_fields() {
            field.clear_sync_dirty();
        }
        for field in storage.persisted_fields() {
            field.clear_persisted_dirty();
        }
    }

    #[test]
    fn an_object_is_dirty_when_something_in_it_is() {
        let (holder, storage) = outer(&json!("a"), BOTH);
        update(&storage);
        assert_eq!(dirty(&storage), (false, false));
        Outer::inner(&holder).borrow_mut().count = 1;
        update(&storage);
        assert_eq!(dirty(&storage), (true, true));

        // Clearing it clears what is in it.
        settle(&storage);
        let inner = Rc::clone(&holder.borrow().inner.as_ref().unwrap().2);
        assert_eq!(dirty(&*inner), (false, false));

        // What waits to be sent is not marked over and over.
        inner.notify_persistence(|| {});
        Outer::inner(&holder).borrow_mut().count = 2;
        update(&storage);
        let marks = storage.sync_mark_count();
        update(&storage);
        assert_eq!(storage.sync_mark_count(), marks);
    }

    #[test]
    fn an_object_that_is_not_to_be_synced_does_not_sync_what_is_in_it() {
        let saved = KeyFlags {
            dest_sync: false,
            ..BOTH
        };
        let (holder, storage) = outer(&json!("a"), saved);
        Outer::inner(&holder).borrow_mut().count = 1;
        update(&storage);
        assert_eq!(dirty(&storage), (false, true));
        let inner = Rc::clone(&holder.borrow().inner.as_ref().unwrap().2);
        assert_eq!(dirty(&*inner), (false, true));
    }

    #[test]
    fn an_object_saves_by_name_and_syncs_by_place() {
        let (holder, storage) = outer(&json!("a"), BOTH);
        *Outer::inner(&holder).borrow_mut() = Holder {
            count: 1,
            label: "x".into(),
            slow: 2,
        };
        let field = storage.find("inner").unwrap();
        let saved = field.read_persisted();
        assert_eq!(
            saved,
            json!({"uid": "a", "payload": {"count": 1, "label": "x"}})
        );
        let sent = field.read_initial_sync();
        assert_eq!(sent, json!({"uid": "a", "payload": [1, 2]}));

        for other in [json!("a"), json!("b"), json!(null)] {
            let (holder, storage) = outer(&other, BOTH);
            let before = holder
                .borrow()
                .inner
                .as_ref()
                .map(|inner| Rc::clone(&inner.1));
            let field = storage.find("inner").unwrap();
            assert!(field.write_persisted(&saved));
            assert_eq!(field.read_persisted(), saved);
            assert!(field.write_initial_sync(&sent));
            assert_eq!(field.read_initial_sync(), sent);
            let is_kept = before.is_some_and(|before| Rc::ptr_eq(&before, &Outer::inner(&holder)));
            assert_eq!(is_kept, other == json!("a"), "{other}");

            assert!(field.write_persisted(&json!(null)));
            assert_eq!(field.read_persisted(), json!(null));
        }

        // Not as many as there are fields, or nothing to make it from.
        assert!(!field.write_initial_sync(&json!({"uid": "a", "payload": [5]})));
        assert!(!field.write_persisted(&json!({"payload": {"count": 5}})));
        assert_eq!(field.read_initial_sync(), sent);
    }

    #[test]
    fn an_object_can_wait_and_have_a_listener() {
        let (inner, inner_storage) = storage();
        let should_sync = Rc::new(Cell::new(false));
        let heard = Rc::new(Cell::new(0));
        let (asked, hears) = (Rc::clone(&should_sync), Rc::clone(&heard));
        let storage_of =
            move |_: &Shared<()>| Some(inner_storage.clone() as Rc<dyn ManagedStorage>);
        let key = ManagedObjectKey::new("inner", BOTH, storage_of)
            .conditional_synced(move |_| asked.get())
            .on_update(move |_| hears.set(hears.get() + 1));
        let mut fields = FieldHolder::new("Outer");
        fields.push(Rc::new(key));
        let outer = FieldManagedStorage::new(fields.create_refs(&Shared::default()));
        inner.borrow_mut().count = 1;
        update(&outer);
        assert_eq!(dirty(&outer), (false, true));
        should_sync.set(true);
        update(&outer);
        assert_eq!(dirty(&outer), (true, true));

        // One field of it makes no sense, and the other is written.
        let mut writer = Writer::new();
        writer.write_bytes(&[0b11]);
        writer.write_value(&json!("no number"));
        writer.write_value(&json!(4));
        let one = BitSet::from_bytes(&[1]);
        assert!(!apply_changes(
            &outer,
            &one,
            &mut Reader::new(writer.as_bytes())
        ));
        assert_eq!(
            (inner.borrow().count, inner.borrow().slow, heard.get()),
            (1, 4, 1)
        );
        assert!(!apply_changes(&outer, &one, &mut Reader::new(&[9])));
        assert_eq!(heard.get(), 1, "nothing was written");
    }

    #[test]
    fn an_object_streams_what_is_dirty_in_it() {
        let (holder, storage) = outer(&json!("a"), BOTH);
        settle(&storage);
        let (other, received) = outer(&json!("a"), BOTH);
        let send = || {
            let mut writer = Writer::new();
            storage
                .find("inner")
                .unwrap()
                .read_sync_to_stream(&mut writer);
            let mut reader = Reader::new(writer.as_bytes());
            let field = received.find("inner").unwrap();
            assert!(field.write_sync_from_stream(&mut reader));
            assert_eq!(reader.remaining(), 0);
            writer.into_bytes().len()
        };
        let nothing = send();
        {
            let inner = Outer::inner(&holder);
            (inner.borrow_mut().count, inner.borrow_mut().slow) = (1, 2);
        }
        update(&storage);
        assert!(send() > nothing);
        let inner = Outer::inner(&other);
        assert_eq!(
            (inner.borrow().count, inner.borrow().slow),
            (1, 0),
            "a lazy one"
        );

        // Another object is dirty all over, and none at all is just that.
        settle(&storage);
        Outer::put(&holder, &json!("b"));
        update(&storage);
        assert!(storage.has_dirty_sync_fields());
        send();
        assert_eq!(other.borrow().inner.as_ref().unwrap().0, "b");
        settle(&storage);
        // It has been marked as often as the one before it had when that was looked at last.
        Outer::inner(&holder).borrow_mut().count = 1;
        update(&storage);
        assert!(storage.has_dirty_sync_fields());
        Outer::put(&holder, &json!(null));
        send();
        assert!(other.borrow().inner.is_none());
    }
}
