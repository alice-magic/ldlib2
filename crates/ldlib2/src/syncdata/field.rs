//! `com.lowdragmc.lowdraglib2.syncdata.field` — the declared descriptor for one managed field.
//!
//! Java's `ManagedKey` holds a `java.lang.reflect.Field` plus a `Type`, and reads eleven annotations
//! off it at runtime. `ManagedFieldHolder.ofCache(clazz)` reflects `getDeclaredFields()` and caches
//! the result per class. `ManagedFieldUtils.createKey(field)` turns one reflected field into a key.
//!
//! Rust has no reflection, so a [`ManagedKey`] *is* the annotation set: the flags are fields, the
//! accessors are closures, and [`FieldHolder`] is declared once per type and shared by `Rc` rather
//! than cached behind a `ConcurrentHashMap`. That is the whole substitution — everything downstream
//! (`ref_impl`, `storage`, `holder`) is unchanged by it.
//!
//! `ManagedFieldUtils.getManagedFields` skips statics and keeps `@Persisted`/`@DescSynced` fields.
//! Here every key you declare is managed, so there is nothing to filter.

use crate::syncdata::accessor::{Accessor, Policy};
use crate::syncdata::ref_impl::{DynRef, Ref};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{to_value, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// What the annotations said about one field.
///
/// `@DescSynced` → `dest_sync`, `@Persisted` → `persisted`, `@DropSaved` → `drop_saved`,
/// `@LazyManaged` → `lazy`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyFlags {
    /// `@DescSynced` — sent to clients watching the holder.
    pub dest_sync: bool,
    /// `@Persisted` — written to disk.
    pub persisted: bool,
    /// `@DropSaved` — dropped rather than kept when the holder is removed.
    pub drop_saved: bool,
    /// `@LazyManaged` — ignores the conditional-sync predicate.
    pub lazy: bool,
}

/// The object-safe face of [`ManagedKey`], which is what [`FieldHolder`] stores.
pub trait DynManagedKey<H> {
    /// The field's name.
    fn name(&self) -> &str;

    /// The annotation flags.
    fn flags(&self) -> KeyFlags;

    /// `@Persisted("otherName")` — the name it is saved under.
    fn persistent_key(&self) -> Option<&str>;

    /// The change-detection policy.
    fn policy(&self) -> Policy;

    /// Read the field out of `holder`.
    fn get_value(&self, holder: &Rc<RefCell<H>>) -> Value;

    /// Write the field back into `holder`.
    fn set_value(&self, holder: &Rc<RefCell<H>>, value: Value);

    /// `ManagedKey.createRef(instance)` — bind this key to one holder.
    fn create_ref(&self, holder: &Rc<RefCell<H>>) -> Rc<dyn DynRef>;
}

/// `field.get(instance)`, bound to a holder type.
pub type FieldGet<T, H> = Rc<dyn Fn(&Rc<RefCell<H>>) -> T>;

/// `field.set(instance, value)`, bound to a holder type.
pub type FieldSet<T, H> = Rc<dyn Fn(&Rc<RefCell<H>>, T)>;

/// `ManagedKey` — everything the annotations said about one field, as a declared value.
pub struct ManagedKey<T, H> {
    name: String,
    flags: KeyFlags,
    persistent_key: Option<String>,
    get: FieldGet<T, H>,
    set: Option<FieldSet<T, H>>,
    accessor: Rc<Accessor<T>>,
}

impl<T, H> ManagedKey<T, H>
where
    T: Clone,
    H: 'static,
{
    /// Start a key. `get` replaces `field.get(instance)`; `set` replaces `field.set(...)` and is
    /// `None` for a read-only field.
    pub fn new(
        name: impl Into<String>,
        get: impl Fn(&Rc<RefCell<H>>) -> T + 'static,
        set: Option<impl Fn(&Rc<RefCell<H>>, T) + 'static>,
        accessor: Accessor<T>,
    ) -> Self {
        Self {
            name: name.into(),
            flags: KeyFlags::default(),
            persistent_key: None,
            get: Rc::new(get),
            set: set.map(|f| Rc::new(f) as Rc<dyn Fn(&Rc<RefCell<H>>, T)>),
            accessor: Rc::new(accessor),
        }
    }

    /// `@DescSynced`.
    pub fn dest_sync(mut self) -> Self {
        self.flags.dest_sync = true;
        self
    }

    /// `@Persisted`.
    pub fn persisted(mut self) -> Self {
        self.flags.persisted = true;
        self
    }

    /// `@DropSaved`.
    pub fn drop_saved(mut self) -> Self {
        self.flags.drop_saved = true;
        self
    }

    /// `@LazyManaged`.
    pub fn lazy(mut self) -> Self {
        self.flags.lazy = true;
        self
    }

    /// `@Persisted("otherName")` — the name it is saved under.
    pub fn persistent_key(mut self, key: impl Into<String>) -> Self {
        self.persistent_key = Some(key.into());
        self
    }

    /// The name.
    pub fn field_name(&self) -> &str {
        &self.name
    }

    /// The flags.
    pub fn key_flags(&self) -> KeyFlags {
        self.flags
    }

    /// The accessor.
    pub fn accessor(&self) -> &Accessor<T> {
        &self.accessor
    }
}

impl<T, H> DynManagedKey<H> for ManagedKey<T, H>
where
    T: Clone + Serialize + DeserializeOwned + 'static,
    H: 'static,
{
    fn name(&self) -> &str {
        &self.name
    }

    fn flags(&self) -> KeyFlags {
        self.flags
    }

    fn persistent_key(&self) -> Option<&str> {
        self.persistent_key.as_deref()
    }

    fn policy(&self) -> Policy {
        self.accessor.policy()
    }

    fn get_value(&self, holder: &Rc<RefCell<H>>) -> Value {
        to_value((self.get)(holder)).unwrap_or(Value::Null)
    }

    fn set_value(&self, holder: &Rc<RefCell<H>>, value: Value) {
        if let (Some(set), Ok(decoded)) = (&self.set, serde_json::from_value::<T>(value)) {
            set(holder, decoded);
        }
    }

    fn create_ref(&self, holder: &Rc<RefCell<H>>) -> Rc<dyn DynRef> {
        let bound = Rc::clone(holder);
        let get = Rc::clone(&self.get);
        let set = self.set.clone();
        let accessor = Rc::clone(&self.accessor);

        let read_bound = Rc::clone(&bound);
        let write_bound = Rc::clone(&bound);
        let read = move || get(&read_bound);
        let write = move |value: T| {
            if let Some(set) = &set {
                set(&write_bound, value);
            }
        };

        let mut built = Ref::new(
            self.name.clone(),
            read,
            write,
            accessor.policy(),
            accessor.mark_rc(),
        );

        if self.flags.lazy {
            built = built.with_lazy();
        }

        Rc::new(built)
    }
}

/// `FieldRefs` — `ManagedFieldUtils.getFieldRefs`'s result.
///
/// Java returns four collections: `syncedRefs`, `persistedRefs`, `nonLazyFields` and a
/// `fieldRefMap`. All four are views over the same `Ref` objects, so this keeps one owned vector
/// and three index lists — the same objects, counted the same ways — and [`FieldRefs::find`]
/// replaces the map, because scanning a handful of refs beats holding them twice.
pub struct FieldRefs {
    /// Every ref created, in key order.
    pub refs: Vec<Rc<dyn DynRef>>,
    /// Indices of refs whose key carries `@DescSynced`.
    pub synced: Vec<usize>,
    /// Indices of refs whose key carries `@Persisted`.
    pub persisted: Vec<usize>,
    /// Indices of refs whose key does *not* carry `@LazyManaged`.
    pub non_lazy: Vec<usize>,
}

impl FieldRefs {
    /// Look a ref up by field name.
    pub fn find(&self, name: &str) -> Option<&dyn DynRef> {
        self.refs
            .iter()
            .find(|r| r.name() == name)
            .map(|r| &**r)
    }

    /// The refs at `indices`.
    pub fn at(&self, indices: &[usize]) -> Vec<&dyn DynRef> {
        indices
            .iter()
            .filter_map(|i| self.refs.get(*i))
            .map(|r| &**r)
            .collect()
    }

    /// How many refs were created.
    pub fn len(&self) -> usize {
        self.refs.len()
    }

    /// Whether no refs were created.
    pub fn is_empty(&self) -> bool {
        self.refs.is_empty()
    }
}

/// `ManagedFieldHolder` — every managed key of one holder type, declared once and shared.
///
/// `ofCache(clazz)` memoises per class and recurses into the superclass. Rust gets the same sharing
/// from `Rc`, and [`FieldHolder::merge`] is the superclass recursion made explicit: a subclass
/// holder starts from its parent's keys and appends its own.
pub struct FieldHolder<H> {
    type_name: &'static str,
    keys: Vec<Rc<dyn DynManagedKey<H>>>,
    by_name: HashMap<String, usize>,
}

impl<H: 'static> FieldHolder<H> {
    /// An empty holder for `type_name`.
    pub fn new(type_name: &'static str) -> Self {
        Self {
            type_name,
            keys: Vec::new(),
            by_name: HashMap::new(),
        }
    }

    /// `ManagedFieldHolder.merge(parent)` — take another holder's keys and append your own.
    pub fn merge(mut self, parent: FieldHolder<H>) -> Self {
        for key in parent.keys {
            self.push(key);
        }
        self
    }

    /// Add a key.
    pub fn push(&mut self, key: Rc<dyn DynManagedKey<H>>) {
        self.by_name.insert(key.name().to_string(), self.keys.len());
        self.keys.push(key);
    }

    /// Every key, in declaration order.
    pub fn fields(&self) -> &[Rc<dyn DynManagedKey<H>>] {
        &self.keys
    }

    /// Look a key up by field name.
    pub fn find(&self, name: &str) -> Option<&dyn DynManagedKey<H>> {
        self.by_name.get(name).map(|i| self.keys[*i].as_ref())
    }

    /// The type name, for diagnostics.
    pub fn type_name(&self) -> &'static str {
        self.type_name
    }

    /// How many keys are declared.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Whether the holder declares nothing.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// `ManagedFieldUtils.getFieldRefs(keys, obj)` — build one ref per key.
    ///
    /// Java's third and fourth arguments, `syncCb` and `persistCb`, are wired by
    /// [`storage::FieldManagedStorage`](crate::syncdata::storage::FieldManagedStorage) instead of
    /// here: a [`DynRef`] has no listener slot once its value type is erased, so the storage keeps
    /// the callbacks and fires them from `notifyFieldUpdate`. That is where Java puts them too, in
    /// `initUpdateListeners`.
    pub fn create_refs(&self, holder: &Rc<RefCell<H>>) -> FieldRefs {
        let mut refs = FieldRefs {
            refs: Vec::with_capacity(self.keys.len()),
            synced: Vec::new(),
            persisted: Vec::new(),
            non_lazy: Vec::new(),
        };

        for key in &self.keys {
            let index = refs.refs.len();
            refs.refs.push(key.create_ref(holder));

            let flags = key.flags();
            if flags.dest_sync {
                refs.synced.push(index);
            }
            if flags.persisted {
                refs.persisted.push(index);
            }
            if !flags.lazy {
                refs.non_lazy.push(index);
            }
        }

        refs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncdata::accessor::Accessor;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Holder {
        count: i32,
        label: String,
    }

    /// Declare a holder's keys the way `ManagedFieldHolder.ofCache` would.
    fn holder_of() -> FieldHolder<Holder> {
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
            .persisted()
            .persistent_key("lbl"),
        ));

        field
    }

    #[test]
    fn key_carries_its_flags() {
        let field = holder_of();
        let count = field.find("count").expect("count is declared");
        assert!(count.flags().dest_sync);
        assert!(count.flags().persisted);
        assert!(!count.flags().lazy);

        let label = field.find("label").expect("label is declared");
        assert!(!label.flags().dest_sync);
        assert_eq!(label.persistent_key(), Some("lbl"));
    }

    #[test]
    fn create_refs_splits_by_flag() {
        let field = holder_of();
        let holder = Rc::new(RefCell::new(Holder::default()));
        let refs = field.create_refs(&holder);

        assert_eq!(refs.synced.len(), 1, "only @DescSynced fields sync");
        assert_eq!(refs.persisted.len(), 2);
        assert_eq!(refs.non_lazy.len(), 2, "neither field is @LazyManaged");
        assert_eq!(refs.len(), 2, "one ref per key, counted once");
    }

    #[test]
    fn refs_read_and_write_through_the_holder() {
        let field = holder_of();
        let holder = Rc::new(RefCell::new(Holder::default()));
        let refs = field.create_refs(&holder);

        let count = refs.find("count").expect("count ref");
        assert_eq!(count.get_value(), serde_json::json!(0));
        count.set_value(serde_json::json!(11));
        assert_eq!(holder.borrow().count, 11);
        assert!(count.is_sync_dirty());

        let label = refs.find("label").expect("label ref");
        label.set_value(serde_json::json!("hi"));
        assert_eq!(holder.borrow().label, "hi");
    }

    #[test]
    fn merge_takes_the_parent_keys() {
        let parent = holder_of();
        let mut child = FieldHolder::new("ChildHolder");
        child.push(Rc::new(
            ManagedKey::new(
                "extra",
                |h: &Rc<RefCell<Holder>>| h.borrow().count,
                None::<fn(&Rc<RefCell<Holder>>, i32)>,
                Accessor::<i32>::read_only(),
            )
            .dest_sync(),
        ));

        let merged = child.merge(parent);
        assert_eq!(merged.len(), 3);
        assert!(merged.find("count").is_some(), "the parent's keys survive");
        assert!(merged.find("extra").is_some());
        assert_eq!(merged.type_name(), "ChildHolder");
    }

    #[test]
    fn lazy_keys_land_outside_non_lazy() {
        let mut field = FieldHolder::new("Holder");
        field.push(Rc::new(
            ManagedKey::new(
                "slow",
                |h: &Rc<RefCell<Holder>>| h.borrow().count,
                None::<fn(&Rc<RefCell<Holder>>, i32)>,
                Accessor::<i32>::unique(),
            )
            .dest_sync()
            .lazy(),
        ));

        let holder = Rc::new(RefCell::new(Holder::default()));
        let refs = field.create_refs(&holder);
        assert_eq!(refs.synced.len(), 1);
        assert_eq!(refs.non_lazy.len(), 0, "@LazyManaged excludes it");
    }

    #[test]
    fn find_returns_none_for_an_unknown_name() {
        let field = holder_of();
        assert!(field.find("nope").is_none());
        assert!(field.find("count").is_some());
    }
}