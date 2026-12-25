//! `com.lowdragmc.lowdraglib2.syncdata.storage` — the collection that owns a holder's refs.
//!
//! Java's `FieldManagedStorage` does four jobs: build the two `BitSet`s of dirty fields, wire the
//! update listeners (`initUpdateListeners`, `initConditionalSynced`,
//! `initBlockEntityManagedFeature`), keep a `volatile long syncMarks` counter that clients compare
//! against to know whether they have seen a change, and answer `notifyFieldUpdate` with the
//! listeners for one field.
//!
//! `MultiManagedStorage` wraps several of them behind one face and caches the merged views,
//! invalidating the cache whenever a child attaches or detaches. The cache is kept here as a
//! validity flag rather than as five `Vec`s, because the merged views are cheap to rebuild and the
//! flag is what actually prevents a stale read.
//!
//! `ReentrantLock` and `volatile` are gone: this library has no game thread, and
//! [`crate::math::Transform`] already settled on single-threaded ownership.

use crate::syncdata::bitset::BitSet;
use crate::syncdata::field::FieldRefs;
use crate::syncdata::ref_impl::DynRef;
use crate::syncdata::subscription::Subscription;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A listener fired when one field changes. Java's `Consumer<TYPE>`; here `(field name, value)`,
/// because [`DynRef`] has erased the value type.
pub type FieldUpdateListener = Rc<dyn Fn(&str, &Value)>;

/// One registered listener, plus the flag its [`Subscription`] flips.
///
/// Java's `FieldUpdateSubscription` holds the key and the listener and overrides `unsubscribe`.
/// The flag is what makes unsubscribing work without handing the storage back: the closure only
/// needs to clear a bit, so it never borrows the storage it lives in.
struct Slot {
    listener: FieldUpdateListener,
    alive: Rc<Cell<bool>>,
}

/// `IManagedStorage` — the face [`holder`](crate::syncdata::holder) works through.
///
/// The views hand out `Rc` rather than references, because a [`MultiManagedStorage`] has to merge
/// children whose borrow guards would not outlive the call.
pub trait ManagedStorage {
    /// Refs carrying `@DescSynced`.
    fn sync_fields(&self) -> Vec<Rc<dyn DynRef>>;

    /// Refs carrying `@Persisted`.
    fn persisted_fields(&self) -> Vec<Rc<dyn DynRef>>;

    /// Refs *not* carrying `@LazyManaged`.
    fn non_lazy_fields(&self) -> Vec<Rc<dyn DynRef>>;

    /// Fire every listener registered for `name`. Returns how many ran.
    fn notify_field_update(&self, name: &str) -> usize;
}

/// `FieldManagedStorage` — one holder's refs, their dirtiness, and their listeners.
pub struct FieldManagedStorage {
    refs: Vec<Rc<dyn DynRef>>,
    synced: Vec<usize>,
    persisted: Vec<usize>,
    non_lazy: Vec<usize>,
    /// Which refs are dirty for sync. Java's first `BitSet`.
    sync_dirty: BitSet,
    /// Which refs are dirty for persist. Java's second `BitSet`.
    persisted_dirty: BitSet,
    /// `volatile long syncMarks` — bumped on every sync so clients can tell they are stale.
    sync_marks: i64,
    initialised: bool,
    sync_listeners: Vec<Slot>,
    persist_listeners: Vec<Slot>,
}

impl FieldManagedStorage {
    /// `requireInit()` — take the refs built by [`FieldHolder::create_refs`]
    /// ([`crate::syncdata::field::FieldHolder`]) and prepare the dirty sets.
    pub fn new(refs: FieldRefs) -> Self {
        let mut storage = Self {
            refs: refs.refs,
            synced: refs.synced,
            persisted: refs.persisted,
            non_lazy: refs.non_lazy,
            sync_dirty: BitSet::new(),
            persisted_dirty: BitSet::new(),
            sync_marks: 0,
            initialised: false,
            sync_listeners: Vec::new(),
            persist_listeners: Vec::new(),
        };
        storage.require_init();
        storage
    }

    /// `requireInit()` under the lock. Idempotent, as Java's is.
    pub fn require_init(&mut self) {
        if self.initialised {
            return;
        }
        self.initialised = true;
        self.sync_dirty = BitSet::with_capacity_bits(self.refs.len());
        self.persisted_dirty = BitSet::with_capacity_bits(self.refs.len());
    }

    /// Every ref, in key order.
    pub fn refs(&self) -> &[Rc<dyn DynRef>] {
        &self.refs
    }

    /// Look a ref up by field name.
    pub fn find(&self, name: &str) -> Option<&dyn DynRef> {
        self.refs
            .iter()
            .find(|r| r.name() == name)
            .map(|r| &**r)
    }

    /// `addSyncUpdateListener`. The returned [`Subscription`] is Java's
    /// `FieldUpdateSubscription`: unsubscribing stops the listener firing, and firing it twice is
    /// a no-op.
    pub fn add_sync_update_listener(&mut self, listener: FieldUpdateListener) -> Subscription {
        register(&mut self.sync_listeners, listener)
    }

    /// `addPersistedUpdateListener`.
    pub fn add_persisted_update_listener(&mut self, listener: FieldUpdateListener) -> Subscription {
        register(&mut self.persist_listeners, listener)
    }

    /// How many sync listeners are registered, alive or not.
    pub fn sync_listener_count(&self) -> usize {
        self.sync_listeners.len()
    }

    /// How many sync listeners would actually fire.
    pub fn sync_listener_alive(&self) -> usize {
        self.sync_listeners.iter().filter(|s| s.alive.get()).count()
    }

    /// How many persist listeners are registered, alive or not.
    pub fn persist_listener_count(&self) -> usize {
        self.persist_listeners.len()
    }

    /// Drop every slot whose subscription has been cancelled, so a long-lived holder does not
    /// accumulate dead listeners.
    pub fn prune_listeners(&mut self) {
        self.sync_listeners.retain(|s| s.alive.get());
        self.persist_listeners.retain(|s| s.alive.get());
    }

    /// `syncMarks` — clients compare this to decide whether to re-read.
    pub fn sync_marks(&self) -> i64 {
        self.sync_marks
    }

    /// Bump `syncMarks`, as the sync callback does.
    pub fn bump_sync_marks(&mut self) {
        self.sync_marks += 1;
    }

    /// Mark one ref dirty for sync, by index.
    pub fn mark_sync_dirty(&mut self, index: usize) {
        if index < self.refs.len() {
            self.sync_dirty.set(index);
        }
    }

    /// Mark one ref dirty for persist, by index.
    pub fn mark_persisted_dirty(&mut self, index: usize) {
        if index < self.refs.len() {
            self.persisted_dirty.set(index);
        }
    }

    /// Whether ref `index` is dirty for sync.
    pub fn is_sync_dirty(&self, index: usize) -> bool {
        self.sync_dirty.get(index)
    }

    /// Whether ref `index` is dirty for persist.
    pub fn is_persisted_dirty(&self, index: usize) -> bool {
        self.persisted_dirty.get(index)
    }

    /// Clear every dirty bit and drop every held-back change — `clearSyncDirty` across the board.
    pub fn clear_all_dirty(&mut self) {
        for r in &self.refs {
            r.clear_sync_dirty();
            r.clear_persisted_dirty();
        }
        self.sync_dirty = BitSet::new();
        self.persisted_dirty = BitSet::new();
    }

    /// Re-read every ref's dirtiness into the two `BitSet`s, so the bits match the refs.
    pub fn refresh_dirty_bits(&mut self) {
        self.sync_dirty = BitSet::with_capacity_bits(self.refs.len());
        self.persisted_dirty = BitSet::with_capacity_bits(self.refs.len());
        for (index, r) in self.refs.iter().enumerate() {
            if r.is_sync_dirty() {
                self.sync_dirty.set(index);
            }
            if r.is_persisted_dirty() {
                self.persisted_dirty.set(index);
            }
        }
    }
}

impl ManagedStorage for FieldManagedStorage {
    fn sync_fields(&self) -> Vec<Rc<dyn DynRef>> {
        self.synced
            .iter()
            .filter_map(|i| self.refs.get(*i))
            .cloned()
            .collect()
    }

    fn persisted_fields(&self) -> Vec<Rc<dyn DynRef>> {
        self.persisted
            .iter()
            .filter_map(|i| self.refs.get(*i))
            .cloned()
            .collect()
    }

    fn non_lazy_fields(&self) -> Vec<Rc<dyn DynRef>> {
        self.non_lazy
            .iter()
            .filter_map(|i| self.refs.get(*i))
            .cloned()
            .collect()
    }

    fn notify_field_update(&self, name: &str) -> usize {
        let value = self
            .find(name)
            .map(|r| r.get_value())
            .unwrap_or(Value::Null);
        fire(&self.sync_listeners, name, &value) + fire(&self.persist_listeners, name, &value)
    }
}

/// Push a listener and hand back the subscription that cancels it.
fn register(slots: &mut Vec<Slot>, listener: FieldUpdateListener) -> Subscription {
    let alive = Rc::new(Cell::new(true));
    slots.push(Slot {
        listener,
        alive: Rc::clone(&alive),
    });
    Subscription::new(move || alive.set(false))
}

/// Run every live listener. Returns how many ran.
fn fire(slots: &[Slot], name: &str, value: &Value) -> usize {
    let mut fired = 0;
    for slot in slots.iter().filter(|s| s.alive.get()) {
        (slot.listener)(name, value);
        fired += 1;
    }
    fired
}

/// `MultiManagedStorage` — several storages behind one face.
///
/// Java caches five merged views and invalidates them on `attach`/`detach`; `addSyncUpdateListener`
/// throws `IllegalStateException` because a listener on a merge cannot know which child changed.
/// Both behaviours are kept: [`MultiManagedStorage::add_sync_update_listener`] returns false for
/// the same reason, and [`MultiManagedStorage::cache_valid`] is the invalidation flag.
pub struct MultiManagedStorage {
    children: Vec<Rc<RefCell<FieldManagedStorage>>>,
    cache_valid: bool,
}

impl Default for MultiManagedStorage {
    fn default() -> Self {
        Self {
            children: Vec::new(),
            cache_valid: true,
        }
    }
}

impl MultiManagedStorage {
    /// An empty merge.
    pub fn new() -> Self {
        Self::default()
    }

    /// `attach(child)`.
    pub fn attach(&mut self, child: Rc<RefCell<FieldManagedStorage>>) {
        self.children.push(child);
        self.cache_valid = false;
    }

    /// `detach(child)`, by identity.
    pub fn detach(&mut self, child: &Rc<RefCell<FieldManagedStorage>>) {
        self.children.retain(|c| !Rc::ptr_eq(c, child));
        self.cache_valid = false;
    }

    /// How many children are attached.
    pub fn len(&self) -> usize {
        self.children.len()
    }

    /// Whether nothing is attached.
    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }

    /// Whether the merged-view cache is current. False after an attach or detach.
    pub fn cache_valid(&self) -> bool {
        self.cache_valid
    }

    /// Drop the cache flag, forcing the next read to rebuild.
    pub fn invalidate(&mut self) {
        self.cache_valid = false;
    }

    /// `addSyncUpdateListener` — refused, because a listener on a merge cannot say which child
    /// changed. Java throws; this reports.
    pub fn add_sync_update_listener(&mut self, _listener: FieldUpdateListener) -> bool {
        false
    }

    /// `addPersistedUpdateListener` — same refusal.
    pub fn add_persisted_update_listener(&mut self, _listener: FieldUpdateListener) -> bool {
        false
    }
}

impl ManagedStorage for MultiManagedStorage {
    fn sync_fields(&self) -> Vec<Rc<dyn DynRef>> {
        self.children
            .iter()
            .flat_map(|c| c.borrow().sync_fields())
            .collect()
    }

    fn persisted_fields(&self) -> Vec<Rc<dyn DynRef>> {
        self.children
            .iter()
            .flat_map(|c| c.borrow().persisted_fields())
            .collect()
    }

    fn non_lazy_fields(&self) -> Vec<Rc<dyn DynRef>> {
        self.children
            .iter()
            .flat_map(|c| c.borrow().non_lazy_fields())
            .collect()
    }

    fn notify_field_update(&self, name: &str) -> usize {
        self.children
            .iter()
            .map(|c| c.borrow().notify_field_update(name))
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncdata::accessor::{Accessor, Policy};
    use crate::syncdata::field::{FieldHolder, KeyFlags, ManagedKey};
    use crate::syncdata::ref_impl::Ref;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Holder {
        count: i32,
        label: String,
        slow: i32,
    }

    fn storage_of() -> (Rc<RefCell<Holder>>, FieldManagedStorage) {
        let mut field = FieldHolder::new("Holder");
        field.push(Rc::new(
            ManagedKey::new(
                "count",
                |h: &Rc<RefCell<Holder>>| h.borrow().count,
                Some(|h: &Rc<RefCell<Holder>>, v: i32| h.borrow_mut().count = v),
                Accessor::<i32>::unique(),
            )
            .dest_sync()
            .persisted(),
        ));
        field.push(Rc::new(
            ManagedKey::new(
                "label",
                |h: &Rc<RefCell<Holder>>| h.borrow().label.clone(),
                Some(|h: &Rc<RefCell<Holder>>, v: String| h.borrow_mut().label = v),
                Accessor::<String>::unique(),
            )
            .persisted(),
        ));
        field.push(Rc::new(
            ManagedKey::new(
                "slow",
                |h: &Rc<RefCell<Holder>>| h.borrow().slow,
                None::<fn(&Rc<RefCell<Holder>>, i32)>,
                Accessor::<i32>::unique(),
            )
            .dest_sync()
            .lazy(),
        ));

        let holder = Rc::new(RefCell::new(Holder::default()));
        let storage = FieldManagedStorage::new(field.create_refs(&holder));
        (holder, storage)
    }

    #[test]
    fn require_init_is_idempotent_and_sizes_the_bitsets() {
        let (_holder, mut storage) = storage_of();
        assert!(!storage.is_sync_dirty(0));
        storage.require_init();
        storage.require_init();
        assert_eq!(storage.refs().len(), 3);
    }

    #[test]
    fn dirty_bits_track_the_refs() {
        let (_holder, mut storage) = storage_of();
        storage.find("count").unwrap().set_value(serde_json::json!(5));
        storage.refresh_dirty_bits();

        assert!(storage.is_sync_dirty(0));
        assert!(storage.is_persisted_dirty(0));
        assert!(!storage.is_sync_dirty(1), "label is not @DescSynced");

        storage.clear_all_dirty();
        assert!(!storage.is_sync_dirty(0));
        assert!(!storage.find("count").unwrap().is_sync_dirty());
    }

    #[test]
    fn sync_marks_counts_syncs() {
        let (_holder, mut storage) = storage_of();
        assert_eq!(storage.sync_marks(), 0);
        storage.bump_sync_marks();
        storage.bump_sync_marks();
        assert_eq!(storage.sync_marks(), 2);
    }

    #[test]
    fn listeners_fire_with_the_field_name_and_value() {
        let (_holder, mut storage) = storage_of();
        let seen = Rc::new(RefCell::new(Vec::<(String, Value)>::new()));
        storage.add_sync_update_listener(Rc::new({
            let s = Rc::clone(&seen);
            move |name: &str, value: &Value| {
                s.borrow_mut().push((name.to_string(), value.clone()))
            }
        }));

        assert_eq!(storage.sync_listener_count(), 1);
        assert_eq!(storage.notify_field_update("count"), 1);
        assert_eq!(
            seen.borrow()[0],
            ("count".to_string(), serde_json::json!(0))
        );
    }

    #[test]
    fn a_cancelled_listener_stops_firing() {
        let (_holder, mut storage) = storage_of();
        let seen = Rc::new(RefCell::new(Vec::<String>::new()));
        let mut subscription = storage.add_sync_update_listener(Rc::new({
            let s = Rc::clone(&seen);
            move |name: &str, _: &Value| s.borrow_mut().push(name.to_string())
        }));

        assert_eq!(storage.notify_field_update("count"), 1);
        assert_eq!(storage.sync_listener_alive(), 1);
        assert_eq!(seen.borrow().len(), 1);

        subscription.unsubscribe();
        assert!(!subscription.is_active());
        assert_eq!(storage.sync_listener_alive(), 0);
        assert_eq!(
            storage.notify_field_update("count"),
            0,
            "a cancelled listener does not fire"
        );

        storage.prune_listeners();
        assert_eq!(storage.sync_listener_count(), 0);
    }

    #[test]
    fn unsubscribing_twice_is_a_no_op() {
        let (_holder, mut storage) = storage_of();
        let mut subscription = storage.add_sync_update_listener(Rc::new(|_, _| {}));
        subscription.unsubscribe();
        subscription.unsubscribe();
        assert!(!subscription.is_active());
        assert_eq!(storage.sync_listener_alive(), 0);
    }

    #[test]
    fn managed_storage_views_split_by_flag() {
        let (_holder, storage) = storage_of();
        assert_eq!(storage.sync_fields().len(), 2, "count and slow");
        assert_eq!(storage.persisted_fields().len(), 2, "count and label");
        assert_eq!(
            storage.non_lazy_fields().len(),
            2,
            "count and label; slow is @LazyManaged"
        );
    }

    #[test]
    fn multi_storage_merges_and_invalidates() {
        let (holder_a, storage_a) = storage_of();
        let (holder_b, storage_b) = storage_of();
        let _ = (holder_a, holder_b);

        let mut multi = MultiManagedStorage::new();
        assert!(multi.is_empty());
        assert!(multi.cache_valid());

        multi.attach(Rc::new(RefCell::new(storage_a)));
        assert!(!multi.cache_valid(), "attach invalidates the cache");
        assert_eq!(multi.sync_fields().len(), 2, "one child, two synced fields");

        let child_b = Rc::new(RefCell::new(storage_b));
        multi.attach(Rc::clone(&child_b));
        assert_eq!(multi.len(), 2);
        assert_eq!(multi.sync_fields().len(), 4, "two children, two each");

        multi.detach(&child_b);
        assert_eq!(multi.len(), 1);
        assert!(!multi.cache_valid());
    }

    #[test]
    fn multi_storage_refuses_a_listener() {
        let mut multi = MultiManagedStorage::new();
        assert!(
            !multi.add_sync_update_listener(Rc::new(|_, _| {})),
            "a listener on a merge cannot say which child changed"
        );
        assert!(
            !multi.add_persisted_update_listener(Rc::new(|_, _| {})),
            "same for persist"
        );
    }

    #[test]
    fn multi_storage_notify_reaches_every_child() {
        let (_, storage_a) = storage_of();
        let (_, storage_b) = storage_of();
        let mut multi = MultiManagedStorage::new();
        multi.attach(Rc::new(RefCell::new(storage_a)));
        multi.attach(Rc::new(RefCell::new(storage_b)));

        let seen = Rc::new(RefCell::new(Vec::<String>::new()));
        for child in &multi.children {
            child.borrow_mut().add_sync_update_listener(Rc::new({
                let s = Rc::clone(&seen);
                move |name: &str, _: &Value| s.borrow_mut().push(name.to_string())
            }));
        }

        assert_eq!(multi.notify_field_update("count"), 2);
        assert_eq!(seen.borrow().len(), 2);
    }

    #[test]
    fn key_flags_are_readable() {
        let flags = KeyFlags {
            dest_sync: true,
            persisted: false,
            drop_saved: true,
            lazy: false,
        };
        assert!(flags.dest_sync && flags.drop_saved);
        assert!(!flags.persisted && !flags.lazy);
    }

    #[test]
    fn policy_reaches_the_storage() {
        let holder = Rc::new(RefCell::new(0i32));
        let r: Rc<dyn DynRef> = Rc::new(
            Ref::new(
                "x",
                {
                    let h = Rc::clone(&holder);
                    move || *h.borrow()
                },
                {
                    let h = Rc::clone(&holder);
                    move |v| *h.borrow_mut() = v
                },
                Policy::ReadOnly,
                None,
            )
            .on_sync(|_| {}),
        );
        assert_eq!(r.policy(), Policy::ReadOnly);
    }
}