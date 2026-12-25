//! `com.lowdragmc.lowdraglib2.syncdata.ref` — a reference to one managed field, carrying its
//! dirtiness.
//!
//! Java has eight ref classes: `Ref` (abstract), `DirectRef`, `UniqueDirectRef`, `MutableDirectRef`,
//! `ReadOnlyRef`, `ReadOnlyManagedRef`, `IManagedReadOnlyRef`, `DirectArrayRef`, `ReadOnlyArrayRef`.
//! They differ in exactly two things — whether writes dirty the field, and how a change is detected
//! — so [`Ref<T>`] holds a [`Policy`] and an optional [`MarkFn`] instead, and
//! [`DynRef`](crate::syncdata::DynRef) is the object-safe face [`storage`](crate::syncdata::storage)
//! collects.
//!
//! # Held-back changes
//!
//! `@ConditionalSynced` fields are held back while a predicate is true. A write made then is not
//! lost: `held_back_change` remembers it and [`Ref::update_sync`] sends it once the predicate lets
//! go. Lazy fields ignore the predicate entirely, which is why every check here is guarded by
//! `!self.lazy`.

use crate::syncdata::accessor::Policy;
use crate::syncdata::mark::MarkFn;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Read a field out of the holder a ref is bound to.
pub type GetFn<T> = Rc<dyn Fn() -> T>;

/// Write a field back into the holder a ref is bound to.
pub type SetFn<T> = Rc<dyn Fn(T)>;

/// `@ConditionalSynced`'s predicate.
pub type CondFn = Rc<dyn Fn() -> bool>;

/// `Ref.setOnSyncListener`, erased to the field name and value.
pub type SyncListener<T> = Rc<dyn Fn(&T)>;

/// `IRef<TYPE>` — one managed field, bound to one holder.
pub struct Ref<T> {
    name: String,
    read: GetFn<T>,
    write: SetFn<T>,
    policy: Policy,
    mark: Option<Rc<dyn MarkFn<T>>>,
    /// `@ReadOnlyManaged`'s serialize uid. When present it, not the mark, decides change.
    version: Option<Rc<dyn Fn() -> u64>>,
    last_uid: RefCell<Option<u64>>,
    /// What the mark function last produced, i.e. what was last sent.
    last_sent: RefCell<Option<T>>,
    lazy: bool,
    conditional: Option<CondFn>,
    sync_dirty: Cell<bool>,
    persisted_dirty: Cell<bool>,
    held_back_change: RefCell<Option<T>>,
    sync_listeners: RefCell<Vec<SyncListener<T>>>,
    persist_listeners: RefCell<Vec<SyncListener<T>>>,
}

impl<T: Clone> Ref<T> {
    /// Build a ref. `read` and `write` capture the holder; `write` is a no-op for a read-only
    /// field, which is how `ReadOnlyRef.setValue` behaves without throwing.
    pub fn new(
        name: impl Into<String>,
        read: impl Fn() -> T + 'static,
        write: impl Fn(T) + 'static,
        policy: Policy,
        mark: Option<Rc<dyn MarkFn<T>>>,
    ) -> Self {
        Self {
            name: name.into(),
            read: Rc::new(read),
            write: Rc::new(write),
            policy,
            mark,
            version: None,
            last_uid: RefCell::new(None),
            last_sent: RefCell::new(None),
            lazy: false,
            conditional: None,
            sync_dirty: Cell::new(false),
            persisted_dirty: Cell::new(false),
            held_back_change: RefCell::new(None),
            sync_listeners: RefCell::new(Vec::new()),
            persist_listeners: RefCell::new(Vec::new()),
        }
    }

    /// `@LazyManaged` — this field ignores the conditional predicate.
    pub fn with_lazy(mut self) -> Self {
        self.lazy = true;
        self
    }

    /// `@ConditionalSynced` — hold writes back while `predicate` is true.
    pub fn with_conditional(mut self, predicate: impl Fn() -> bool + 'static) -> Self {
        self.conditional = Some(Rc::new(predicate));
        self
    }

    /// `@ReadOnlyManaged`'s serialize method, used as the change detector.
    pub fn with_version(mut self, version: impl Fn() -> u64 + 'static) -> Self {
        self.version = Some(Rc::new(version));
        self
    }

    /// `Ref.setOnSyncListener`.
    pub fn on_sync(self, listener: impl Fn(&T) + 'static) -> Self {
        self.sync_listeners.borrow_mut().push(Rc::new(listener));
        self
    }

    /// `Ref.setOnPersistedListener`.
    pub fn on_persist(self, listener: impl Fn(&T) + 'static) -> Self {
        self.persist_listeners.borrow_mut().push(Rc::new(listener));
        self
    }

    /// The field's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The change-detection policy.
    pub fn policy(&self) -> Policy {
        self.policy
    }

    /// Read the current value.
    pub fn get(&self) -> T {
        (self.read)()
    }

    /// Write a new value, dirtying the field unless the policy is [`Policy::ReadOnly`].
    pub fn set(&self, value: T) {
        (self.write)(value);
        if self.policy != Policy::ReadOnly {
            self.mark_as_dirty();
        }
    }

    /// `IRef.isSyncDirty`.
    pub fn is_sync_dirty(&self) -> bool {
        self.sync_dirty.get()
    }

    /// `IRef.isPersistedDirty`.
    pub fn is_persisted_dirty(&self) -> bool {
        self.persisted_dirty.get()
    }

    /// `Ref.clearSyncDirty` — which also drops a held-back change, as Java's does.
    pub fn clear_sync_dirty(&self) {
        self.sync_dirty.set(false);
        self.held_back_change.borrow_mut().take();
    }

    /// `Ref.clearPersistedDirty`.
    pub fn clear_persisted_dirty(&self) {
        self.persisted_dirty.set(false);
    }

    /// `IRef.isHeldBack` — whether `@ConditionalSynced` is currently holding this field.
    pub fn is_held_back(&self) -> bool {
        self.conditional.as_ref().is_some_and(|f| f())
    }

    /// `Ref.markAsDirty`. Routes to `heldBackChange` when the predicate holds the field back.
    pub fn mark_as_dirty(&self) {
        if !self.lazy && self.is_held_back() {
            *self.held_back_change.borrow_mut() = Some((self.read)());
            return;
        }
        self.update();
    }

    /// `Ref.update` — final in Java, and here too: it routes through the predicate before
    /// [`update_sync`](Self::update_sync).
    pub fn update(&self) {
        if !self.lazy && self.is_held_back() {
            *self.held_back_change.borrow_mut() = Some((self.read)());
            return;
        }
        self.update_sync();
    }

    /// `Ref.updateSync` — compare against what was last sent and fire the sync listeners.
    fn update_sync(&self) {
        let value = (self.read)();

        // Flush anything remembered while the predicate held the field back.
        if let Some(pending) = self.held_back_change.borrow_mut().take() {
            *self.last_sent.borrow_mut() = Some(pending.clone());
            self.sync_dirty.set(true);
            self.persisted_dirty.set(true);
            for listener in self.sync_listeners.borrow().iter() {
                listener(&pending);
            }
            for listener in self.persist_listeners.borrow().iter() {
                listener(&pending);
            }
            return;
        }

        if !self.changed(&value) {
            return;
        }
        *self.last_sent.borrow_mut() = Some(value.clone());

        self.sync_dirty.set(true);
        self.persisted_dirty.set(true);
        for listener in self.sync_listeners.borrow().iter() {
            listener(&value);
        }
        for listener in self.persist_listeners.borrow().iter() {
            listener(&value);
        }
    }

    /// Whether `value` differs from what was last sent.
    fn changed(&self, value: &T) -> bool {
        if let Some(version) = &self.version {
            let uid = version();
            let seen = *self.last_uid.borrow();
            return match seen {
                Some(previous) if previous == uid => false,
                _ => {
                    *self.last_uid.borrow_mut() = Some(uid);
                    true
                }
            };
        }
        match &self.mark {
            Some(mark) => match self.last_sent.borrow().as_ref() {
                Some(previous) => mark.are_different(previous, value),
                None => true,
            },
            // UniqueDirectRef: no mark to compare, so every write counts.
            None => true,
        }
    }

    /// Force a sync regardless of dirtiness — `ISyncManagedHolder.sync(true)`.
    pub fn force_update(&self) {
        self.sync_dirty.set(true);
        self.persisted_dirty.set(true);
        let value = (self.read)();
        for listener in self.sync_listeners.borrow().iter() {
            listener(&value);
        }
    }
}

/// The object-safe face of [`Ref<T>`], which is what [`storage`](crate::syncdata::storage) holds.
///
/// Values cross this boundary as [`serde_json::Value`], the crate's one representation.
pub trait DynRef {
    /// The field's name.
    fn name(&self) -> &str;

    /// The change-detection policy.
    fn policy(&self) -> Policy;

    /// Read the value.
    fn get_value(&self) -> Value;

    /// Write the value.
    fn set_value(&self, value: Value);

    /// `isSyncDirty`.
    fn is_sync_dirty(&self) -> bool;

    /// `isPersistedDirty`.
    fn is_persisted_dirty(&self) -> bool;

    /// `clearSyncDirty`.
    fn clear_sync_dirty(&self);

    /// `clearPersistedDirty`.
    fn clear_persisted_dirty(&self);

    /// `markAsDirty`.
    fn mark_as_dirty(&self);

    /// `update`.
    fn update(&self);
}

impl<T> DynRef for Ref<T>
where
    T: Clone + Serialize + DeserializeOwned,
{
    fn name(&self) -> &str {
        Ref::name(self)
    }

    fn policy(&self) -> Policy {
        Ref::policy(self)
    }

    fn get_value(&self) -> Value {
        serde_json::to_value(Ref::get(self)).unwrap_or(Value::Null)
    }

    fn set_value(&self, value: Value) {
        if let Ok(decoded) = serde_json::from_value::<T>(value) {
            Ref::set(self, decoded);
        }
    }

    fn is_sync_dirty(&self) -> bool {
        Ref::is_sync_dirty(self)
    }

    fn is_persisted_dirty(&self) -> bool {
        Ref::is_persisted_dirty(self)
    }

    fn clear_sync_dirty(&self) {
        Ref::clear_sync_dirty(self)
    }

    fn clear_persisted_dirty(&self) {
        Ref::clear_persisted_dirty(self)
    }

    fn mark_as_dirty(&self) {
        Ref::mark_as_dirty(self)
    }

    fn update(&self) {
        Ref::update(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncdata::mark::LazyMark;
    use std::cell::RefCell;

    /// A holder plus a ref into it, the way `ManagedFieldUtils.createRef` builds one.
    fn harness(initial: i32) -> (Rc<RefCell<i32>>, Ref<i32>) {
        let holder = Rc::new(RefCell::new(initial));
        let ref_ = Ref::new(
            "count",
            {
                let h = Rc::clone(&holder);
                move || *h.borrow()
            },
            {
                let h = Rc::clone(&holder);
                move |v| *h.borrow_mut() = v
            },
            Policy::Mutable,
            Some(Rc::new(LazyMark) as Rc<dyn MarkFn<i32>>),
        );
        (holder, ref_)
    }

    #[test]
    fn write_dirties_and_clear() {
        let (_holder, ref_) = harness(0);
        assert!(!ref_.is_sync_dirty());
        ref_.set(1);
        assert!(ref_.is_sync_dirty());
        assert!(ref_.is_persisted_dirty());
        ref_.clear_sync_dirty();
        assert!(!ref_.is_sync_dirty());
    }

    #[test]
    fn equal_write_does_not_dirty_under_a_mark() {
        let (_holder, ref_) = harness(5);
        ref_.update(); // establishes the baseline
        ref_.clear_sync_dirty();
        ref_.set(5);
        assert!(
            !ref_.is_sync_dirty(),
            "LazyMark says 5 == 5, so nothing changed"
        );
        ref_.set(6);
        assert!(ref_.is_sync_dirty());
    }

    #[test]
    fn unique_policy_always_dirties() {
        let holder = Rc::new(RefCell::new(0i32));
        let ref_ = Ref::new(
            "count",
            {
                let h = Rc::clone(&holder);
                move || *h.borrow()
            },
            {
                let h = Rc::clone(&holder);
                move |v| *h.borrow_mut() = v
            },
            Policy::Unique,
            None,
        );
        ref_.set(0);
        assert!(ref_.is_sync_dirty(), "no mark means every write counts");
    }

    #[test]
    fn read_only_policy_never_dirties() {
        let holder = Rc::new(RefCell::new(0i32));
        let ref_ = Ref::new(
            "locked",
            {
                let h = Rc::clone(&holder);
                move || *h.borrow()
            },
            {
                let h = Rc::clone(&holder);
                move |v| *h.borrow_mut() = v
            },
            Policy::ReadOnly,
            Some(Rc::new(LazyMark) as Rc<dyn MarkFn<i32>>),
        );
        ref_.set(9);
        assert_eq!(*holder.borrow(), 9, "the write still lands");
        assert!(!ref_.is_sync_dirty(), "a read-only field never dirties");
    }

    #[test]
    fn conditional_holds_a_change_back_then_releases_it() {
        let held = Rc::new(Cell::new(true));
        let holder = Rc::new(RefCell::new(0i32));
        let seen = Rc::new(RefCell::new(Vec::<i32>::new()));

        let ref_ = {
            let s = Rc::clone(&seen);
            Ref::new(
                "gated",
                {
                    let h = Rc::clone(&holder);
                    move || *h.borrow()
                },
                {
                    let h = Rc::clone(&holder);
                    move |v| *h.borrow_mut() = v
                },
                Policy::Unique,
                None,
            )
            .with_conditional({
                let h = Rc::clone(&held);
                move || h.get()
            })
            .on_sync(move |v| s.borrow_mut().push(*v))
        };

        assert!(ref_.is_held_back());
        ref_.set(7);
        assert!(
            ref_.is_held_back(),
            "the predicate still holds, so the change is remembered"
        );
        assert!(seen.borrow().is_empty(), "nothing sent yet");

        held.set(false);
        assert!(!ref_.is_held_back());
        ref_.update();
        assert_eq!(*seen.borrow(), vec![7], "the held-back change is sent now");
    }

    #[test]
    fn lazy_fields_ignore_the_predicate() {
        let held = Rc::new(Cell::new(true));
        let holder = Rc::new(RefCell::new(0i32));
        let seen = Rc::new(RefCell::new(Vec::<i32>::new()));

        let ref_ = {
            let s = Rc::clone(&seen);
            Ref::new(
                "lazy",
                {
                    let h = Rc::clone(&holder);
                    move || *h.borrow()
                },
                {
                    let h = Rc::clone(&holder);
                    move |v| *h.borrow_mut() = v
                },
                Policy::Unique,
                None,
            )
            .with_lazy()
            .with_conditional({
                let h = Rc::clone(&held);
                move || h.get()
            })
            .on_sync(move |v| s.borrow_mut().push(*v))
        };

        ref_.set(3);
        assert_eq!(*seen.borrow(), vec![3], "lazy sends straight through");
    }

    #[test]
    fn version_decides_change_for_read_only_managed() {
        let uid = Rc::new(Cell::new(0u64));
        let holder = Rc::new(RefCell::new(0i32));
        let ref_ = Ref::new(
            "managed",
            {
                let h = Rc::clone(&holder);
                move || *h.borrow()
            },
            {
                let h = Rc::clone(&holder);
                move |v| *h.borrow_mut() = v
            },
            Policy::Unique,
            None,
        )
        .with_version({
            let u = Rc::clone(&uid);
            move || u.get()
        });

        ref_.update();
        ref_.clear_sync_dirty();

        // Same uid, different value: no change, because the uid is the contract.
        ref_.set(1);
        assert!(!ref_.is_sync_dirty());

        uid.set(1);
        ref_.update();
        assert!(ref_.is_sync_dirty(), "a new uid is a change");
    }

    #[test]
    fn dyn_ref_round_trips_through_json() {
        let (holder, ref_) = harness(4);
        let dyn_ref: &dyn DynRef = &ref_;
        assert_eq!(dyn_ref.name(), "count");
        assert_eq!(dyn_ref.get_value(), serde_json::json!(4));
        dyn_ref.set_value(serde_json::json!(6));
        assert_eq!(*holder.borrow(), 6);
        assert_eq!(dyn_ref.get_value(), serde_json::json!(6));
    }

    #[test]
    fn force_update_sends_even_when_clean() {
        let holder = Rc::new(RefCell::new(2i32));
        let seen = Rc::new(RefCell::new(Vec::<i32>::new()));
        let ref_ = {
            let s = Rc::clone(&seen);
            Ref::new(
                "count",
                {
                    let h = Rc::clone(&holder);
                    move || *h.borrow()
                },
                {
                    let h = Rc::clone(&holder);
                    move |v| *h.borrow_mut() = v
                },
                Policy::Unique,
                None,
            )
            .on_sync(move |v| s.borrow_mut().push(*v))
        };

        ref_.force_update();
        assert_eq!(*seen.borrow(), vec![2]);
    }
}