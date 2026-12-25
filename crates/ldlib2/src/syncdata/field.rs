//! `com.lowdragmc.lowdraglib2.syncdata.field`, `ManagedFieldUtils` and `annotation/` — what is declared
//! about the fields of a type.
//!
//! Java's `ManagedKey` holds a `java.lang.reflect.Field`, and the annotations on it are read at
//! runtime. Rust has no reflection, so a key is declared: it has a closure that reads the field and one
//! that writes it, and the annotations are methods of it. [`FieldHolder`] is the list of them, made once
//! per type and shared by `Rc`, where Java has a cache by class. Every key declared is a managed one, so
//! there is nothing for `getManagedFields` to look through.
//!
//! # The eleven annotations
//!
//! | Java | Here |
//! |---|---|
//! | `@DescSynced` | [`ManagedKey::dest_sync`] |
//! | `@Persisted` | [`ManagedKey::persisted`], and [`persistent_key`](ManagedKey::persistent_key) for its `key`. `subPersisted` and `subFlattenPersisted` are [`SubField`](crate::utils::persisted_parser::SubField)s: only `PersistedParser` looks at them, in Java too |
//! | `@DropSaved` | [`ManagedKey::drop_saved`] |
//! | `@LazyManaged` | [`ManagedKey::lazy`] |
//! | `@RequireRerender` | [`ManagedKey::require_rerender`] |
//! | `@ConditionalSynced` | [`ManagedKey::conditional_synced`]. The method it names is a closure |
//! | `@UpdateListener` | [`ManagedKey::on_update`]. The method it names is a closure |
//! | `@ReadOnlyManaged` | [`ReadOnlyManaged`], which holds the three methods it names |
//! | `@RPCMethod` | an [`RpcMethod`], added with [`FieldHolder::push_rpc`] |
//! | `@ManagedCodec` | the key's own two closures. What they read and write is what is saved, and need not be the type of the field: see below |
//! | `@SkipPersistedValue` | [`PersistedParser::skip`](crate::utils::persisted_parser::PersistedParser::skip). Only `PersistedParser` looks at it, in Java too |
//!
//! A `@ManagedCodec` that saves a block position as one number is a key of type `i64`:
//!
//! ```
//! # use std::{cell::RefCell, rc::Rc};
//! # use ldlib2::syncdata::{Accessor, DynManagedKey, ManagedKey};
//! struct Machine {
//!     target: (i32, i32),
//! }
//! let target = ManagedKey::new(
//!     "target",
//!     |m: &Rc<RefCell<Machine>>| i64::from(m.borrow().target.0) << 32 | i64::from(m.borrow().target.1),
//!     Some(|m: &Rc<RefCell<Machine>>, packed: i64| {
//!         m.borrow_mut().target = ((packed >> 32) as i32, packed as i32);
//!     }),
//!     Accessor::unique(),
//! );
//! let machine = Rc::new(RefCell::new(Machine { target: (1, 2) }));
//! assert_eq!(target.get_value(&machine), 4294967298_i64);
//! ```
//!
//! And a map whose keys are not text, which JSON does not have, is a key of type `Vec<(K, V)>`. One of the
//! map's own type would be [encoded](crate::syncdata::encode) as null: neither saved nor synced.
//!
//! # Fields that are managed objects
//!
//! A field whose type is `IManaged` itself is a [`ManagedObjectKey`]. It is not read as one value but
//! through the storage of its own fields.
//!
//! No closure here is ever called with the holder borrowed. The refs made from a key keep the holder
//! alive, so what they are stored in should not be in the holder.

use crate::syncdata::accessor::Accessor;
use crate::syncdata::r#ref::{FieldContent, ObjectContent, Ref};
use crate::syncdata::rpc::{BoundRpc, RpcMethod};
use crate::syncdata::storage::{FieldUpdateListener, ManagedStorage};
use crate::syncdata::value::{decode, encode};
use crate::syncdata::var::{ReadOnlyManaged, Var};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The annotations that say nothing more than being there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyFlags {
    /// `@DescSynced` — sent to the clients that see the holder.
    pub dest_sync: bool,
    /// `@Persisted` — saved with the holder.
    pub persisted: bool,
    /// `@DropSaved` — also saved into the item that a broken block drops, where a field that is only
    /// persisted is lost.
    pub drop_saved: bool,
    /// `@LazyManaged` — not looked at for changes. It is dirty when somebody says so, with
    /// [`ManagedStorage::mark_dirty`].
    pub lazy: bool,
    /// `@RequireRerender` — the holder has to be drawn anew when a sync changed it.
    pub rerender: bool,
}

/// The object-safe face of a key, which is what [`FieldHolder`] stores. The type of the field is gone.
pub trait DynManagedKey<H> {
    /// The field's name.
    fn name(&self) -> &str;

    /// The annotation flags.
    fn flags(&self) -> KeyFlags;

    /// `@Persisted("otherName")` — the name it is saved under.
    fn persistent_key(&self) -> Option<&str>;

    /// Read the field out of `holder`, as it is saved.
    fn get_value(&self, holder: &Rc<RefCell<H>>) -> Value {
        self.create_ref(holder).read_persisted()
    }

    /// Write the field back into `holder`. One that cannot hold `value` stays as it is, and a list goes
    /// without what is [unreadable](decode) in it.
    fn set_value(&self, holder: &Rc<RefCell<H>>, value: Value) {
        self.create_ref(holder).write_persisted(&value);
    }

    /// `ManagedKey.createRef(instance)` — bind this key to one holder.
    fn create_ref(&self, holder: &Rc<RefCell<H>>) -> Ref;

    /// The method `@UpdateListener` names, on one holder.
    fn update_listener(&self, _holder: &Rc<RefCell<H>>) -> Option<FieldUpdateListener> {
        None
    }
}

/// `field.get(instance)`, bound to a holder type.
pub type FieldGet<T, H> = Rc<dyn Fn(&Rc<RefCell<H>>) -> T>;

/// `field.set(instance, value)`, bound to a holder type.
pub type FieldSet<T, H> = Rc<dyn Fn(&Rc<RefCell<H>>, T)>;

/// `@ConditionalSynced`'s method.
type Condition<T, H> = Rc<dyn Fn(&Rc<RefCell<H>>, &T) -> bool>;

/// `@UpdateListener`'s method.
type OnUpdate<T, H> = Rc<dyn Fn(&Rc<RefCell<H>>, T, T)>;

/// `ManagedKey` — everything the annotations said about one field, as a declared value.
pub struct ManagedKey<T, H> {
    name: String,
    flags: KeyFlags,
    persistent_key: Option<String>,
    get: FieldGet<T, H>,
    set: Option<FieldSet<T, H>>,
    accessor: Accessor<T>,
    condition: Option<Condition<T, H>>,
    on_update: Option<OnUpdate<T, H>>,
    managed: Option<ReadOnlyManaged<H>>,
}

impl<T, H> ManagedKey<T, H>
where
    T: Clone,
    H: 'static,
{
    /// Start a key. `get` replaces `field.get(instance)`; `set` replaces `field.set(...)` and is
    /// `None` for a field that nothing is ever loaded into.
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
            set: set.map(|f| Rc::new(f) as FieldSet<T, H>),
            accessor,
            condition: None,
            on_update: None,
            managed: None,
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

    /// `@RequireRerender`.
    pub fn require_rerender(mut self) -> Self {
        self.flags.rerender = true;
        self
    }

    /// `@Persisted("otherName")` — the name it is saved under.
    pub fn persistent_key(mut self, key: impl Into<String>) -> Self {
        self.persistent_key = Some(key.into());
        self
    }

    /// `@ConditionalSynced` — `should_sync` is given the value, and a change waits while it is false.
    /// The field is saved regardless.
    pub fn conditional_synced(
        mut self,
        should_sync: impl Fn(&Rc<RefCell<H>>, &T) -> bool + 'static,
    ) -> Self {
        self.condition = Some(Rc::new(should_sync));
        self
    }

    /// `@UpdateListener` — called with the old and the new value when a sync wrote the field.
    pub fn on_update(mut self, listener: impl Fn(&Rc<RefCell<H>>, T, T) + 'static) -> Self {
        self.on_update = Some(Rc::new(listener));
        self
    }

    /// `@ReadOnlyManaged`.
    pub fn read_only_managed(mut self, managed: ReadOnlyManaged<H>) -> Self {
        self.managed = Some(managed);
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

/// What both kinds of key add to a ref.
fn finish<H: 'static>(
    built: Ref,
    persistent_key: &Option<String>,
    managed: &Option<ReadOnlyManaged<H>>,
    holder: &Rc<RefCell<H>>,
) -> Ref {
    let built = built.with_persistent_key(persistent_key.clone());
    match managed {
        Some(managed) => built.with_managed(managed.bind(holder)),
        None => built,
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

    fn get_value(&self, holder: &Rc<RefCell<H>>) -> Value {
        match self.managed {
            Some(_) => self.create_ref(holder).read_persisted(),
            None => encode(&(self.get)(holder)),
        }
    }

    fn set_value(&self, holder: &Rc<RefCell<H>>, value: Value) {
        if self.managed.is_some() {
            self.create_ref(holder).write_persisted(&value);
        } else if let (Some(set), Some((decoded, _))) = (&self.set, decode(&value)) {
            set(holder, decoded);
        }
    }

    fn create_ref(&self, holder: &Rc<RefCell<H>>) -> Ref {
        let (get, bound) = (Rc::clone(&self.get), Rc::clone(holder));
        let set = self.set.clone().map(|set| {
            let bound = Rc::clone(holder);
            move |value| set(&bound, value)
        });
        let content = FieldContent::new(Var::field(move || get(&bound), set), &self.accessor);
        let mut built = Ref::new(&self.name, self.flags, content);
        if let Some(should_sync) = self.condition.clone() {
            let (get, bound) = (Rc::clone(&self.get), Rc::clone(holder));
            built = built.with_condition(move || should_sync(&bound, &get(&bound)));
        }
        finish(built, &self.persistent_key, &self.managed, holder)
    }

    fn update_listener(&self, holder: &Rc<RefCell<H>>) -> Option<FieldUpdateListener> {
        let (listener, bound) = (self.on_update.clone()?, Rc::clone(holder));
        Some(Rc::new(move |_, old, new| {
            if let (Ok(old), Ok(new)) = (T::deserialize(old), T::deserialize(new)) {
                listener(&bound, old, new);
            }
        }))
    }
}

/// `@ConditionalSynced`'s method, when there is no value to give it.
type AskHolder<H> = Rc<dyn Fn(&Rc<RefCell<H>>) -> bool>;

/// `@UpdateListener`'s method, likewise.
type TellHolder<H> = Rc<dyn Fn(&Rc<RefCell<H>>)>;

/// Finds the storage of the object in a field, or none while the field is null.
type ObjectOf<H> = Rc<dyn Fn(&Rc<RefCell<H>>) -> Option<Rc<dyn ManagedStorage>>>;

/// `ManagedKey`, for a field that is an `IManaged`: an object with managed fields of its own.
///
/// It is saved as a map of its persisted fields, and only what is dirty in it is synced. When its key
/// is not `@DescSynced`, nothing in it is synced, whatever its own fields say, and the same goes for
/// `@Persisted`.
///
/// Loading writes into the object that is there. A field that can hold one object or another, or none,
/// needs a [`ReadOnlyManaged`].
pub struct ManagedObjectKey<H> {
    name: String,
    flags: KeyFlags,
    persistent_key: Option<String>,
    object: ObjectOf<H>,
    condition: Option<AskHolder<H>>,
    on_update: Option<TellHolder<H>>,
    managed: Option<ReadOnlyManaged<H>>,
}

impl<H: 'static> ManagedObjectKey<H> {
    /// Declare the field. `object` is `getSyncStorage()` of what is in it.
    pub fn new(
        name: impl Into<String>,
        flags: KeyFlags,
        object: impl Fn(&Rc<RefCell<H>>) -> Option<Rc<dyn ManagedStorage>> + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            flags,
            persistent_key: None,
            object: Rc::new(object),
            condition: None,
            on_update: None,
            managed: None,
        }
    }

    /// `@ConditionalSynced`, as [`ManagedKey::conditional_synced`].
    pub fn conditional_synced(
        mut self,
        should_sync: impl Fn(&Rc<RefCell<H>>) -> bool + 'static,
    ) -> Self {
        self.condition = Some(Rc::new(should_sync));
        self
    }

    /// `@UpdateListener` — called when a sync wrote something in the object. In Java it is given the
    /// object twice.
    pub fn on_update(mut self, listener: impl Fn(&Rc<RefCell<H>>) + 'static) -> Self {
        self.on_update = Some(Rc::new(listener));
        self
    }

    /// `@Persisted("otherName")` — the name it is saved under.
    pub fn persistent_key(mut self, key: impl Into<String>) -> Self {
        self.persistent_key = Some(key.into());
        self
    }

    /// `@ReadOnlyManaged`.
    pub fn read_only_managed(mut self, managed: ReadOnlyManaged<H>) -> Self {
        self.managed = Some(managed);
        self
    }

    fn content(&self, holder: &Rc<RefCell<H>>) -> ObjectContent {
        let (object, holder) = (Rc::clone(&self.object), Rc::clone(holder));
        ObjectContent::new(move || object(&holder))
    }
}

impl<H: 'static> DynManagedKey<H> for ManagedObjectKey<H> {
    fn name(&self) -> &str {
        &self.name
    }

    fn flags(&self) -> KeyFlags {
        self.flags
    }

    fn persistent_key(&self) -> Option<&str> {
        self.persistent_key.as_deref()
    }

    fn create_ref(&self, holder: &Rc<RefCell<H>>) -> Ref {
        let mut built = Ref::new(&self.name, self.flags, self.content(holder));
        if let Some(should_sync) = self.condition.clone() {
            let bound = Rc::clone(holder);
            built = built.with_condition(move || should_sync(&bound));
        }
        finish(built, &self.persistent_key, &self.managed, holder)
    }

    fn update_listener(&self, holder: &Rc<RefCell<H>>) -> Option<FieldUpdateListener> {
        let (listener, bound) = (self.on_update.clone()?, Rc::clone(holder));
        Some(Rc::new(move |_, _, _| listener(&bound)))
    }
}

/// `ManagedFieldUtils.FieldRefs`, and what else `requireInit` finds on a holder. It goes into a
/// [`FieldManagedStorage`](crate::syncdata::storage::FieldManagedStorage).
///
/// Java sorts the refs into four collections. That is what their [`flags`](Ref::flags) say.
#[derive(Default)]
pub struct FieldRefs {
    /// One ref per key, in the order of the keys. Each is dirty: nobody has it yet.
    pub refs: Vec<Rc<Ref>>,
    /// The `@UpdateListener`s, each with its field.
    pub listeners: Vec<(Rc<Ref>, FieldUpdateListener)>,
    /// The `@RPCMethod`s.
    pub rpc_methods: Vec<BoundRpc>,
}

/// `ManagedFieldHolder` — every managed key and RPC method of one holder type, declared once and
/// shared.
///
/// `ofCache(clazz)` memoises per class and recurses into the superclass. Rust gets the same sharing
/// from `Rc`, and [`FieldHolder::merge`] is the superclass recursion made explicit.
pub struct FieldHolder<H> {
    type_name: &'static str,
    keys: Vec<Rc<dyn DynManagedKey<H>>>,
    /// The first key of each name. Keys are only ever added, so this cannot go stale.
    by_name: HashMap<String, usize>,
    rpc_methods: Vec<RpcMethod<H>>,
}

impl<H: 'static> FieldHolder<H> {
    /// An empty holder for `type_name`.
    pub fn new(type_name: &'static str) -> Self {
        Self {
            type_name,
            keys: Vec::new(),
            by_name: HashMap::new(),
            rpc_methods: Vec::new(),
        }
    }

    /// `ManagedFieldHolder.merge(parent)` — the superclass, whose keys come after this type's own.
    ///
    /// A method with the name of one here is overridden by it. A field is not: as in Java there are two
    /// then, both synced and saved, and [`find`](Self::find) returns this type's. They need different
    /// [persistent keys](ManagedKey::persistent_key), or the parent's is the one that is saved.
    pub fn merge(mut self, parent: FieldHolder<H>) -> Self {
        for key in parent.keys {
            self.push(key);
        }
        for method in parent.rpc_methods {
            // A Java method that is overridden is called on the subclass, whichever class it is found on.
            if self.rpc_method(&method.meta().name).is_none() {
                self.rpc_methods.push(method);
            }
        }
        self
    }

    /// Add a key. [`find`](Self::find) returns the first of a name.
    pub fn push(&mut self, key: Rc<dyn DynManagedKey<H>>) {
        let index = self.keys.len();
        self.by_name.entry(key.name().to_string()).or_insert(index);
        self.keys.push(key);
    }

    /// `@RPCMethod` — add a method, in place of the one of that name.
    pub fn push_rpc(&mut self, method: RpcMethod<H>) {
        self.rpc_methods
            .retain(|known| known.meta().name != method.meta().name);
        self.rpc_methods.push(method);
    }

    /// Every key, in declaration order.
    pub fn fields(&self) -> &[Rc<dyn DynManagedKey<H>>] {
        &self.keys
    }

    /// `getSyncedFieldIndex` — the key of that name.
    pub fn find(&self, name: &str) -> Option<&dyn DynManagedKey<H>> {
        self.by_name.get(name).map(|i| self.keys[*i].as_ref())
    }

    /// `getRpcMethodMap().get(name)`.
    pub fn rpc_method(&self, name: &str) -> Option<&RpcMethod<H>> {
        self.rpc_methods.iter().find(|m| m.meta().name == name)
    }

    /// The type name, for diagnostics.
    pub fn type_name(&self) -> &'static str {
        self.type_name
    }

    /// How many keys are declared.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Whether the holder declares no key.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// `ManagedFieldUtils.getFieldRefs(keys, obj)` — one ref per key, for one holder.
    ///
    /// The two callbacks Java passes in are for the storage to know what is dirty, and it sets them
    /// itself.
    pub fn create_refs(&self, holder: &Rc<RefCell<H>>) -> FieldRefs {
        let mut made = FieldRefs::default();
        for key in &self.keys {
            let field = Rc::new(key.create_ref(holder));
            field.mark_as_new();
            if let Some(listener) = key.update_listener(holder) {
                made.listeners.push((Rc::clone(&field), listener));
            }
            made.refs.push(field);
        }
        let rpc_methods = self.rpc_methods.iter().map(|method| method.bind(holder));
        made.rpc_methods = rpc_methods.collect();
        made
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncdata::accessor::Accessor;
    use crate::syncdata::rpc::{RpcMethodMeta, RpcSender};
    use crate::syncdata::wire::Reader;
    use serde_json::json;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Holder {
        count: i32,
        label: String,
        called: Vec<&'static str>,
    }

    type Shared = Rc<RefCell<Holder>>;

    fn count() -> ManagedKey<i32, Holder> {
        ManagedKey::new(
            "count",
            |h: &Shared| h.borrow().count,
            Some(|h: &Shared, v| h.borrow_mut().count = v),
            Accessor::unique(),
        )
    }

    /// Declare a holder's keys the way `ManagedFieldHolder.ofCache` would.
    fn holder_of() -> FieldHolder<Holder> {
        let mut field = FieldHolder::new("Holder");
        field.push(Rc::new(count().dest_sync().persisted()));
        let label = ManagedKey::new(
            "label",
            |h: &Shared| h.borrow().label.clone(),
            Some(|h: &Shared, v| h.borrow_mut().label = v),
            Accessor::unique(),
        );
        field.push(Rc::new(label.persisted().persistent_key("lbl")));
        field
    }

    /// An RPC method that says which one it is.
    fn rpc(name: &str, says: &'static str) -> RpcMethod<Holder> {
        RpcMethod::new(RpcMethodMeta::new(name, vec![]), move |h: &Shared, _, _| {
            h.borrow_mut().called.push(says);
        })
    }

    #[test]
    fn key_carries_its_flags() {
        let field = holder_of();
        let flags = field.find("count").expect("count is declared").flags();
        let expected = KeyFlags {
            dest_sync: true,
            persisted: true,
            ..KeyFlags::default()
        };
        assert_eq!(flags, expected);
        let label = field.find("label").expect("label is declared");
        assert!(!label.flags().dest_sync);
        assert_eq!(label.persistent_key(), Some("lbl"));
        let key = count().lazy().drop_saved().require_rerender();
        let flags = key.key_flags();
        assert!(flags.lazy && flags.drop_saved && flags.rerender);
        assert!(field.find("nope").is_none());
    }

    #[test]
    fn refs_read_and_write_through_the_holder() {
        let holder = Shared::default();
        let refs = holder_of().create_refs(&holder).refs;
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].read_persisted(), json!(0));
        assert!(refs[0].write_persisted(&json!(11)));
        assert_eq!(holder.borrow().count, 11);
        assert_eq!(refs[1].persisted_key(), "lbl");
        assert!(refs[1].write_persisted(&json!("hi")));
        assert_eq!(holder.borrow().label, "hi");
    }

    #[test]
    fn a_list_is_written_without_what_is_unreadable_in_it() {
        type Slots = Rc<RefCell<Vec<Option<i32>>>>;
        let key = ManagedKey::new(
            "slots",
            |s: &Slots| s.borrow().clone(),
            Some(|s: &Slots, v| *s.borrow_mut() = v),
            Accessor::unique(),
        );
        let slots = Slots::default();
        key.set_value(&slots, json!([1, "x", 3]));
        assert_eq!(*slots.borrow(), [Some(1), None, Some(3)]);
        assert!(!key.create_ref(&slots).write_persisted(&json!(["x", 5])));
        assert_eq!(*slots.borrow(), [None, Some(5)], "though it says that something was");
    }

    #[test]
    fn a_new_ref_is_dirty_since_nobody_has_it() {
        let refs = holder_of().create_refs(&Shared::default()).refs;
        assert!(refs[0].is_sync_dirty() && refs[0].is_persisted_dirty());
        assert!(!refs[1].is_sync_dirty() && refs[1].is_persisted_dirty());
    }

    #[test]
    fn an_empty_holder_has_no_refs() {
        let field = FieldHolder::<Holder>::new("Nothing");
        assert!(field.is_empty() && field.fields().is_empty());
        let made = field.create_refs(&Shared::default());
        assert!(made.refs.is_empty() && made.listeners.is_empty() && made.rpc_methods.is_empty());
    }

    #[test]
    fn a_condition_and_a_listener_are_given_the_value() {
        let key = count()
            .dest_sync()
            .conditional_synced(|h, value| *value > 0 && h.borrow().label.is_empty())
            .on_update(|h, old, new| h.borrow_mut().label = format!("{old} to {new}"));
        let holder = Shared::default();
        let created = key.create_ref(&holder);
        for (value, is_synced) in [(-1, false), (5, true)] {
            holder.borrow_mut().count = value;
            created.update();
            assert_eq!(created.is_sync_dirty(), is_synced, "{value}");
        }
        let listener = key.update_listener(&holder).unwrap();
        listener("count", &json!(1), &json!("no number"));
        assert_eq!(holder.borrow().label, "");
        listener("count", &json!(1), &json!(2));
        assert_eq!(holder.borrow().label, "1 to 2");
        assert!(count().update_listener(&holder).is_none());
    }

    #[test]
    fn a_field_that_has_to_be_made_first_is_saved_with_what_to_make() {
        // What `count` means depends on `label`: another one starts at a hundred.
        let managed = ReadOnlyManaged::new(
            |h: &Shared| json!(h.borrow().label),
            |h, uid| {
                let label = uid.as_str().unwrap_or_default().to_owned();
                (h.borrow_mut().label, h.borrow_mut().count) = (label, 100);
            },
        );
        let key = count().persisted().read_only_managed(managed);
        let holder = Shared::default();
        (holder.borrow_mut().label, holder.borrow_mut().count) = ("a".into(), 7);
        let saved = key.get_value(&holder);
        assert_eq!(saved, json!({"uid": "a", "payload": 7}));

        let other = Shared::default();
        key.set_value(&other, saved);
        assert_eq!(
            (other.borrow().label.as_str(), other.borrow().count),
            ("a", 7)
        );
        key.set_value(&other, json!({"uid": "b"}));
        assert_eq!(
            (other.borrow().label.as_str(), other.borrow().count),
            ("b", 100)
        );
        key.set_value(&other, json!(5));
        assert_eq!(other.borrow().count, 100, "that is not how it is saved");
    }

    #[test]
    fn a_new_field_goes_out_whatever_its_condition_says() {
        let mut fields = FieldHolder::new("Holder");
        let never = count().dest_sync().persisted();
        fields.push(Rc::new(never.conditional_synced(|_, _| false)));
        let refs = fields.create_refs(&Shared::default()).refs;
        assert!(refs[0].is_sync_dirty() && refs[0].is_persisted_dirty());
    }

    #[test]
    fn a_map_whose_keys_are_not_text_is_a_key_of_pairs() {
        type Places = Rc<RefCell<BTreeMap<(i32, i32), String>>>;
        let key = ManagedKey::new(
            "places",
            |p: &Places| p.borrow().clone().into_iter().collect::<Vec<_>>(),
            Some(|p: &Places, pairs: Vec<_>| *p.borrow_mut() = pairs.into_iter().collect()),
            Accessor::unique(),
        );
        let places = Places::default();
        let field = key.dest_sync().create_ref(&places);
        places.borrow_mut().insert((1, 2), "a".into());
        field.update();
        assert!(field.is_sync_dirty());
        let saved = field.read_persisted();
        assert_eq!(saved, json!([[[1, 2], "a"]]));
        let before = places.take();
        assert!(field.write_persisted(&saved));
        assert_eq!(*places.borrow(), before);
    }

    #[test]
    fn what_a_type_declares_hides_what_its_parent_does() {
        let mut parent = holder_of();
        parent.push_rpc(rpc("open", "parent"));
        parent.push_rpc(rpc("close", "parent"));
        let mut child = FieldHolder::new("ChildHolder");
        let twice = |h: &Shared| h.borrow().count * 2;
        let own = ManagedKey::new("count", twice, None::<fn(&Shared, i32)>, Accessor::unique());
        child.push(Rc::new(own));
        child.push_rpc(rpc("open", "replaced"));
        child.push_rpc(rpc("open", "child"));

        let merged = child.merge(parent);
        assert_eq!((merged.type_name(), merged.len()), ("ChildHolder", 3));
        let holder = Shared::default();
        holder.borrow_mut().count = 4;
        assert_eq!(merged.find("count").unwrap().get_value(&holder), json!(8));
        assert!(merged.find("label").is_some(), "the parent's keys survive");

        for method in merged.create_refs(&holder).rpc_methods {
            method
                .invoke(&RpcSender::Server, &mut Reader::new(&[]))
                .unwrap();
        }
        assert_eq!(holder.borrow().called, ["child", "parent"]);
        assert!(merged.rpc_method("nope").is_none());
    }
}
