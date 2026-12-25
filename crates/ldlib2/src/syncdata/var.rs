//! `com.lowdragmc.lowdraglib2.syncdata.var` — where a managed field's value lives.
//!
//! Java splits this into six classes because each one reaches the value differently: `FieldVar`
//! reflects `field.get(instance)`, `ReadOnlyVar` caches a `WeakReference` and throws on `set`,
//! `ManagedHolderVar.of` wraps a constant, `ArrayVar` indexes an array, `IReadOnlyManagedVar`
//! round-trips through serialize/deserialize methods. Rust gets the same six behaviours from one
//! [`Var<T>`] whose *storage* is an enum and whose *flags* are set at construction, because the
//! only thing those classes differ in is where the value comes from.
//!
//! `ManagedHolderVar.ofNull(type)`'s primitive-to-wrapper map has no counterpart: a Rust generic
//! already knows whether it was handed `i32` or `Option<i32>`, so `Var::defaulted()` covers it.

use serde_json::Value;
use std::cell::RefCell;
use std::rc::Rc;

/// Where a [`Var`]'s value comes from.
enum Access<T> {
    /// The var owns the value. `ManagedHolderVar.of` does this; `FieldVar` never does.
    Owned(RefCell<T>),
    /// Reads and writes through the holder that owns the field. `FieldVar` does this.
    ///
    /// `set` is absent for a read-only field, which is exactly what `ReadOnlyVar.set` throwing
    /// `UnsupportedOperationException` expresses.
    Borrowed {
        get: Rc<dyn Fn() -> T>,
        set: Option<Rc<dyn Fn(T)>>,
    },
}

/// `IVar<TYPE>` — one managed field, however it is stored.
pub struct Var<T> {
    name: String,
    read_only: bool,
    lazy: bool,
    access: Access<T>,
}

impl<T: Clone> Var<T> {
    /// `FieldVar` — a field reached through the holder.
    ///
    /// `get` replaces `field.get(instance)`; `set` replaces `field.set(instance, value)` and is
    /// `None` for a read-only field.
    pub fn field(
        name: impl Into<String>,
        read_only: bool,
        lazy: bool,
        get: impl Fn() -> T + 'static,
        set: Option<impl Fn(T) + 'static>,
    ) -> Self {
        Self {
            name: name.into(),
            read_only,
            lazy,
            access: Access::Borrowed {
                get: Rc::new(get),
                set: set.map(|f| Rc::new(f) as Rc<dyn Fn(T)>),
            },
        }
    }

    /// `ManagedHolderVar.of(value)` — a var wrapping a value the var owns.
    pub fn owned(name: impl Into<String>, value: T) -> Self {
        Self {
            name: name.into(),
            read_only: false,
            lazy: false,
            access: Access::Owned(RefCell::new(value)),
        }
    }

    /// `ManagedHolderVar.ofNull(type)` / `ofType(type)` — a var whose value is the type's default.
    pub fn defaulted(name: impl Into<String>) -> Self
    where
        T: Default,
    {
        Self::owned(name, T::default())
    }

    /// Read the current value.
    ///
    /// For a [`Borrowed`](Access::Borrowed) field this clones out of the holder, which is what
    /// `field.get` plus a cast does in Java.
    pub fn get(&self) -> T {
        match &self.access {
            Access::Owned(cell) => cell.borrow().clone(),
            Access::Borrowed { get, .. } => get(),
        }
    }

    /// Write a new value. Returns false when the field is read-only, which is
    /// `ReadOnlyVar.set` throwing rather than silently dropping.
    pub fn set(&self, value: T) -> bool {
        match &self.access {
            Access::Owned(cell) => {
                *cell.borrow_mut() = value;
                true
            }
            Access::Borrowed { set, .. } => match set {
                Some(set) => {
                    set(value);
                    true
                }
                None => false,
            },
        }
    }

    /// The field's name, as `@Persisted("otherName")` would rename it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// `IVar.isReadOnly`.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// `IVar.isLazy` — a lazy field ignores the conditional-sync predicate entirely.
    pub fn is_lazy(&self) -> bool {
        self.lazy
    }

    /// Mark the var read-only. Used by `@ReadOnlyManaged`, whose field is writable inside the
    /// holder but not from outside.
    pub fn mark_read_only(&mut self) {
        self.read_only = true;
    }

    /// Mark the var lazy.
    pub fn mark_lazy(&mut self) {
        self.lazy = true;
    }
}

/// `ArrayVar<TYPE>` — a `Var` over an array, with element access.
///
/// Java's version exists because `T[]` is not an `IVar<T>`; here `Vec<T>` is just another `T`, so
/// this is a thin indexing layer rather than a second storage model.
pub struct ArrayVar<T> {
    var: Var<Vec<T>>,
}

impl<T: Clone> ArrayVar<T> {
    /// Wrap a `Var<Vec<T>>`.
    pub fn new(var: Var<Vec<T>>) -> Self {
        Self { var }
    }

    /// The underlying var, for sync and persist wiring.
    pub fn var(&self) -> &Var<Vec<T>> {
        &self.var
    }

    /// Element read. Out of range yields `None` rather than throwing.
    pub fn get(&self, index: usize) -> Option<T> {
        self.var.get().get(index).cloned()
    }

    /// Element write. Out of range yields false rather than throwing.
    pub fn set(&self, index: usize, value: T) -> bool {
        let mut items = self.var.get();
        match items.get_mut(index) {
            Some(slot) => {
                *slot = value;
                self.var.set(items)
            }
            None => false,
        }
    }

    /// How many elements there are.
    pub fn len(&self) -> usize {
        self.var.get().len()
    }

    /// Whether the array is empty.
    pub fn is_empty(&self) -> bool {
        self.var.get().is_empty()
    }
}

/// `IReadOnlyManagedVar` — a read-only field the holder can still serialize and rebuild.
///
/// `@ReadOnlyManaged(serializeMethod = …, deserializeMethod = …)` marks a field whose real value
/// lives somewhere the holder controls. Reading it goes *through* the two methods, so a caller
/// gets a rebuilt copy and cannot mutate the original — the whole reason `ReadOnlyManagedRef`
/// exists.
/// `@ReadOnlyManaged`'s serialize method: a uid plus the payload.
pub type SerializeFn<T> = Rc<dyn Fn(&T) -> (u64, Value)>;

/// `@ReadOnlyManaged`'s deserialize method.
pub type DeserializeFn<T> = Rc<dyn Fn(u64, &Value) -> T>;

pub struct ManagedVar<T> {
    inner: Var<T>,
    /// `(uid, payload)` — the uid lets [`ReadOnlyManagedRef`] notice a change without comparing
    /// payloads, which is `serializeUid`'s job.
    serialize: SerializeFn<T>,
    deserialize: DeserializeFn<T>,
}

impl<T: Clone> ManagedVar<T> {
    /// Build from a var plus the two methods.
    pub fn new(
        inner: Var<T>,
        serialize: impl Fn(&T) -> (u64, Value) + 'static,
        deserialize: impl Fn(u64, &Value) -> T + 'static,
    ) -> Self {
        Self {
            inner,
            serialize: Rc::new(serialize),
            deserialize: Rc::new(deserialize),
        }
    }

    /// The underlying var.
    pub fn var(&self) -> &Var<T> {
        &self.inner
    }

    /// Read a *rebuilt* copy, going through serialize then deserialize.
    pub fn get(&self) -> T {
        let raw = self.inner.get();
        let (uid, payload) = (self.serialize)(&raw);
        (self.deserialize)(uid, &payload)
    }

    /// The uid of the current value, for change detection.
    pub fn uid(&self) -> u64 {
        (self.serialize)(&self.inner.get()).0
    }

    /// The payload of the current value.
    pub fn payload(&self) -> Value {
        (self.serialize)(&self.inner.get()).1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    #[test]
    fn owned_var_reads_and_writes() {
        let var = Var::owned("count", 7i32);
        assert_eq!(var.get(), 7);
        assert!(var.set(9));
        assert_eq!(var.get(), 9);
        assert!(!var.is_read_only());
    }

    #[test]
    fn defaulted_var_uses_the_default() {
        let var: Var<Vec<i32>> = Var::defaulted("items");
        assert_eq!(var.get(), Vec::<i32>::new());
    }

    #[test]
    fn borrowed_var_goes_through_the_holder() {
        let holder = Rc::new(RefCell::new(3i32));
        let var = Var::field(
            "count",
            false,
            false,
            {
                let h = Rc::clone(&holder);
                move || *h.borrow()
            },
            Some({
                let h = Rc::clone(&holder);
                move |v| *h.borrow_mut() = v
            }),
        );

        assert_eq!(var.get(), 3);
        assert!(var.set(4));
        assert_eq!(*holder.borrow(), 4, "the write must reach the holder");
    }

    #[test]
    fn read_only_var_refuses_writes() {
        let var = Var::field("locked", true, false, || 1i32, None::<fn(i32)>);
        assert!(var.is_read_only());
        assert!(!var.set(2), "ReadOnlyVar.set throws in Java; here it reports false");
        assert_eq!(var.get(), 1);
    }

    #[test]
    fn lazy_flag_is_carried() {
        let mut var = Var::owned("x", 0i32);
        assert!(!var.is_lazy());
        var.mark_lazy();
        assert!(var.is_lazy());
    }

    #[test]
    fn array_var_indexes_elements() {
        let var = ArrayVar::new(Var::owned("slots", vec![1i32, 2, 3]));
        assert_eq!(var.len(), 3);
        assert_eq!(var.get(1), Some(2));
        assert_eq!(var.get(9), None, "out of range yields None, not a panic");
        assert!(var.set(1, 20));
        assert_eq!(var.get(1), Some(20));
        assert!(!var.set(9, 30));
        assert_eq!(var.len(), 3);
    }

    #[test]
    fn managed_var_rebuilds_on_read() {
        // The "real" value is a private counter; reading hands back a snapshot.
        let store = Rc::new(RefCell::new(0i32));
        let var = Var::field(
            "ticks",
            true,
            false,
            {
                let s = Rc::clone(&store);
                move || *s.borrow()
            },
            None::<fn(i32)>,
        );
        let managed = ManagedVar::new(
            var,
            |v: &i32| (*v as u64, json!({ "ticks": v })),
            |_uid, payload| payload["ticks"].as_i64().unwrap_or(0) as i32,
        );

        assert_eq!(managed.get(), 0);
        assert_eq!(managed.uid(), 0);
        assert_eq!(managed.payload(), json!({ "ticks": 0 }));

        *store.borrow_mut() = 5;
        assert_eq!(managed.get(), 5, "the read must go through the methods");
        assert_eq!(managed.uid(), 5);
    }
}