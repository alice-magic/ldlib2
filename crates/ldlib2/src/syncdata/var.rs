//! `com.lowdragmc.lowdraglib2.syncdata.var` — where a managed field's value lives.
//!
//! | Java | Here |
//! |---|---|
//! | `IVar`, and `FieldVar` with its eight subclasses for primitives | [`Var::field`] |
//! | `ManagedHolderVar.of`, `ofNull` and `ofType` | [`Var::owned`], [`Var::defaulted`] |
//! | `ReadOnlyVar` | a [`Var`] without a setter. Java throws when one is set; [`Var::set`] returns false |
//! | `ArrayVar` and its nine subclasses | [`ArrayVar`] |
//! | `IReadOnlyManagedVar`, and `@ReadOnlyManaged` | [`ReadOnlyManaged`] |
//!
//! `isPrimitive` asks whether the value can be null, which is whether `T` is an `Option`.

use serde_json::Value;
use std::cell::RefCell;
use std::rc::Rc;

/// `IVar<TYPE>` — reads and writes one value, wherever it is.
pub struct Var<T> {
    get: Rc<dyn Fn() -> T>,
    set: Option<Rc<dyn Fn(T)>>,
}

impl<T: 'static> Var<T> {
    /// `FieldVar` — a field, read by `get` and written by `set`. Without a `set` it is read-only.
    pub fn field(get: impl Fn() -> T + 'static, set: Option<impl Fn(T) + 'static>) -> Self {
        Self {
            get: Rc::new(get),
            set: set.map(|set| Rc::new(set) as Rc<dyn Fn(T)>),
        }
    }

    /// `ManagedHolderVar.of(value)` — a value that is nobody's field.
    pub fn owned(value: T) -> Self
    where
        T: Clone,
    {
        let cell = Rc::new(RefCell::new(value));
        let read = Rc::clone(&cell);
        Self::field(
            move || read.borrow().clone(),
            Some(move |value| {
                cell.replace(value);
            }),
        )
    }

    /// `ManagedHolderVar.ofNull(type)` and `ofType(type)`.
    pub fn defaulted() -> Self
    where
        T: Clone + Default,
    {
        Self::owned(T::default())
    }

    /// `value`.
    pub fn get(&self) -> T {
        (self.get)()
    }

    /// `set`. False when it is read-only.
    pub fn set(&self, value: T) -> bool {
        let set = self.set.as_ref().map(|set| set(value));
        set.is_some()
    }

    /// Whether there is no way to set it.
    pub fn is_read_only(&self) -> bool {
        self.set.is_none()
    }
}

/// `ArrayVar<TYPE, TYPE_ARRAY>` — the elements of an array that is a [`Var`].
pub struct ArrayVar<T> {
    var: Var<Vec<T>>,
}

impl<T: Clone + 'static> ArrayVar<T> {
    /// The elements of `var`.
    pub fn new(var: Var<Vec<T>>) -> Self {
        Self { var }
    }

    /// The array itself.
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

/// Something said about an object of type `H`.
type Of<H, T> = Rc<dyn Fn(&Rc<RefCell<H>>) -> T>;

/// Puts the object with a uid into a field of an `H`.
type Create<H> = Rc<dyn Fn(&Rc<RefCell<H>>, &Value)>;

/// `@ReadOnlyManaged` and `IReadOnlyManagedVar` — a field whose value cannot be sent, only made anew.
///
/// Such a field holds an object of a kind that has to be known before its data means anything: a
/// `Box<dyn Trait>`, or one that is there or not. The *uid* says which. It goes ahead of the data, and
/// a side that has another object makes the right one first.
///
/// The methods the annotation names are closures here. In Java they are given the value or return it,
/// where these are given the holder, and so can be about something that has no type to speak of.
pub struct ReadOnlyManaged<H> {
    uid: Of<H, Value>,
    create: Create<H>,
    is_dirty: Option<Of<H, bool>>,
}

impl<H> Clone for ReadOnlyManaged<H> {
    fn clone(&self) -> Self {
        Self {
            uid: Rc::clone(&self.uid),
            create: Rc::clone(&self.create),
            is_dirty: self.is_dirty.clone(),
        }
    }
}

impl<H: 'static> ReadOnlyManaged<H> {
    /// `serializeMethod` and `deserializeMethod`. `uid` is null while the field is. `create` puts the
    /// object with this uid into the field, and none for null.
    pub fn new(
        uid: impl Fn(&Rc<RefCell<H>>) -> Value + 'static,
        create: impl Fn(&Rc<RefCell<H>>, &Value) + 'static,
    ) -> Self {
        Self {
            uid: Rc::new(uid),
            create: Rc::new(create),
            is_dirty: None,
        }
    }

    /// `onDirtyMethod` — whether the object changed since it was last asked, instead of looking.
    pub fn on_dirty(mut self, is_dirty: impl Fn(&Rc<RefCell<H>>) -> bool + 'static) -> Self {
        self.is_dirty = Some(Rc::new(is_dirty));
        self
    }

    /// `IReadOnlyManagedVar.fromManagedKey` — for the field of one holder.
    pub(super) fn bind(&self, holder: &Rc<RefCell<H>>) -> ManagedVar {
        let bound = |ask: &Of<H, Value>| {
            let (ask, holder) = (Rc::clone(ask), Rc::clone(holder));
            Box::new(move || ask(&holder))
        };
        let (create, object) = (Rc::clone(&self.create), Rc::clone(holder));
        ManagedVar {
            uid: bound(&self.uid),
            create: Box::new(move |uid| create(&object, uid)),
            is_dirty: self.is_dirty.clone().map(|is_dirty| {
                let holder = Rc::clone(holder);
                Box::new(move || is_dirty(&holder)) as Box<dyn Fn() -> bool>
            }),
        }
    }
}

/// A [`ReadOnlyManaged`] of one holder.
pub(super) struct ManagedVar {
    /// `serializeUid`.
    pub(super) uid: Box<dyn Fn() -> Value>,
    /// `deserializeUid`, and the `set` after it.
    pub(super) create: Box<dyn Fn(&Value)>,
    /// `checkIsDirty`, when `hasDirtyChecker`.
    pub(super) is_dirty: Option<Box<dyn Fn() -> bool>>,
}

impl ManagedVar {
    /// Has the field hold the object with this uid. The one there stays when it is that already.
    pub(super) fn ensure(&self, uid: &Value) {
        if (self.uid)() != *uid {
            (self.create)(uid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn owned_var_reads_and_writes() {
        let var = Var::owned(7i32);
        assert_eq!(var.get(), 7);
        assert!(var.set(9));
        assert_eq!(var.get(), 9);
        assert!(!var.is_read_only());
        assert!(Var::<Vec<i32>>::defaulted().get().is_empty());
    }

    #[test]
    fn a_field_is_the_holders() {
        let holder = Rc::new(RefCell::new(3i32));
        let (read, write) = (Rc::clone(&holder), Rc::clone(&holder));
        let var = Var::field(
            move || *read.borrow(),
            Some(move |v| *write.borrow_mut() = v),
        );
        assert_eq!(var.get(), 3);
        assert!(var.set(4));
        assert_eq!(*holder.borrow(), 4, "the write must reach the holder");
    }

    #[test]
    fn read_only_var_refuses_writes() {
        let var = Var::field(|| 1i32, None::<fn(i32)>);
        assert!(var.is_read_only());
        assert!(!var.set(2), "ReadOnlyVar.set throws in Java");
        assert_eq!(var.get(), 1);
    }

    #[test]
    fn array_var_indexes_elements() {
        let var = ArrayVar::new(Var::owned(vec![1i32, 2, 3]));
        assert_eq!((var.len(), var.is_empty()), (3, false));
        assert_eq!(var.get(1), Some(2));
        assert_eq!(var.get(9), None, "out of range yields None, not a panic");
        assert!(var.set(1, 20));
        assert_eq!(var.var().get(), [1, 20, 3]);
        assert!(!var.set(9, 30));
        assert_eq!(var.len(), 3);
    }

    #[test]
    fn an_object_is_made_only_when_it_is_another() {
        let holder = Rc::new(RefCell::new((String::from("a"), 0)));
        type Shared = Rc<RefCell<(String, i32)>>;
        let managed = ReadOnlyManaged::new(
            |h: &Shared| json!(h.borrow().0),
            |h: &Shared, uid| {
                let mut h = h.borrow_mut();
                h.0 = uid.as_str().unwrap_or_default().to_owned();
                h.1 += 1;
            },
        );
        let var = managed.bind(&holder);
        var.ensure(&json!("a"));
        assert_eq!(holder.borrow().1, 0, "it is that one already");
        var.ensure(&json!("b"));
        assert_eq!(*holder.borrow(), ("b".to_string(), 1));
        assert!(var.is_dirty.is_none());
        let checked = managed.on_dirty(|h| h.borrow().1 > 0).bind(&holder);
        assert!(checked.is_dirty.is_some_and(|is_dirty| is_dirty()));
    }
}
