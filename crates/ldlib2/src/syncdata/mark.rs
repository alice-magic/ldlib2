//! `IMarkFunction` and `com.lowdragmc.lowdraglib2.syncdata.mark` — deciding whether a value changed.
//!
//! A field is not told when it changes. It is looked at, and compared to what it was the last time. A
//! *mark* is what is kept of a value for that, and has to be a copy: a value that is shared changes
//! in both places at once.
//!
//! In Java a mark can be of any type, `IMarkFunction<TYPE, MARK>`, and refs keep it as an `Object`.
//! Here it is a [`Value`], which can hold what each of Java's marks does:
//!
//! | Java | Here |
//! |---|---|
//! | `IMarkFunction.LAZY`, `copyMark`, `codecMark`, `SavedTagMark` | [`EncodedMark`]: the value as it is saved |
//! | `ContentVersionStrategy` | [`ContentVersionMark`]: one number |
//! | `customMark`, `IMarkFunction.Simple` | [`ClosureMark`] |
//! | `ItemHandlerStrategy`, `FluidStorageStrategy` | [`EncodedMark`]. They are there to compare a stack without writing it to NBT; an [`ItemStack`](crate::utils::data::ItemStack) here is plain data |
//!
//! # The registry
//!
//! [`MarkStrategies`] has a mod say how a type that is not its own is compared. Java asks each strategy
//! whether it takes the value's class, and asks again when the class changes, since a field can hold
//! any subclass of its type. A Rust field holds its type and no other, so a strategy is registered for
//! a type, and looking it up once is enough. `WithFallback` and `Marked`, which keep a mark together
//! with the strategy that made it, are gone with that.

use serde::Serialize;
use serde_json::{Value, json};
use std::any::{Any, TypeId};
use std::rc::Rc;

use crate::syncdata::content_version::ContentVersion;
use crate::syncdata::value::encode;

/// `IMarkFunction<TYPE, MARK>` — see [the module](self) for what a mark is.
pub trait MarkFn<T: ?Sized> {
    /// `obtainManagedMark` — what to keep of `value`.
    fn obtain_mark(&self, value: &T) -> Value;

    /// `areDifferent` — whether `value` is no longer the one `mark` was obtained from.
    fn are_different(&self, mark: &Value, value: &T) -> bool;

    /// `updateMark` — the new mark, or `None` when `value` did not change. Worth writing when both come
    /// from the same work, and then has to agree with the two above.
    fn update_mark(&self, mark: &Value, value: &T) -> Option<Value> {
        self.are_different(mark, value)
            .then(|| self.obtain_mark(value))
    }
}

/// `CodecMark` — compares what would be saved. Notices anything that would make a difference, and is
/// what a field without a mark function of its own gets.
#[derive(Debug, Clone, Copy, Default)]
pub struct EncodedMark;

impl<T: Serialize + ?Sized> MarkFn<T> for EncodedMark {
    fn obtain_mark(&self, value: &T) -> Value {
        encode(value)
    }

    fn are_different(&self, mark: &Value, value: &T) -> bool {
        encode(value) != *mark
    }

    fn update_mark(&self, mark: &Value, value: &T) -> Option<Value> {
        Some(encode(value)).filter(|new| new != mark)
    }
}

/// `ContentVersionStrategy` — compares by [`ContentVersion`], for a value that is large, and counts its
/// changes.
#[derive(Debug, Clone, Copy, Default)]
pub struct ContentVersionMark;

impl<T: ContentVersion + ?Sized> MarkFn<T> for ContentVersionMark {
    fn obtain_mark(&self, value: &T) -> Value {
        json!(value.content_version())
    }

    fn are_different(&self, mark: &Value, value: &T) -> bool {
        mark.as_i64() != Some(value.content_version())
    }
}

/// `IMarkFunction.Simple` — a mark function made of two closures.
pub struct ClosureMark<M, E> {
    mark: M,
    is_same: E,
}

impl<M, E> ClosureMark<M, E> {
    /// `customMark(managedMarkFunction, areEqualFunction)` — `is_same` compares a mark to a value.
    pub fn new<T>(mark: M, is_same: E) -> Self
    where
        M: Fn(&T) -> Value,
        E: Fn(&Value, &T) -> bool,
    {
        Self { mark, is_same }
    }
}

impl<T, M, E> MarkFn<T> for ClosureMark<M, E>
where
    M: Fn(&T) -> Value,
    E: Fn(&Value, &T) -> bool,
{
    fn obtain_mark(&self, value: &T) -> Value {
        (self.mark)(value)
    }

    fn are_different(&self, mark: &Value, value: &T) -> bool {
        !(self.is_same)(mark, value)
    }
}

/// `MarkStrategies` — which mark function a type is compared with.
///
/// A static in Java. It is a value here, as every registry in this crate is.
#[derive(Default)]
pub struct MarkStrategies {
    /// The one to ask first is first.
    entries: Vec<Entry>,
}

struct Entry {
    owner: TypeId,
    priority: i32,
    /// An `Rc<dyn MarkFn<T>>`, for the `T` that `owner` is.
    strategy: Box<dyn Any>,
}

impl MarkStrategies {
    /// `ContentVersionStrategy`'s priority, for one that should come before all others.
    pub const FIRST: i32 = -1;

    /// Without any strategy.
    pub fn new() -> Self {
        Self::default()
    }

    /// `register(strategy, priority)`. Lower priorities are asked first, and equal ones in the order
    /// they were registered.
    pub fn register<T: 'static>(&mut self, strategy: Rc<dyn MarkFn<T>>, priority: i32) {
        let index = self.entries.partition_point(|e| e.priority <= priority);
        let entry = Entry {
            owner: TypeId::of::<T>(),
            priority,
            strategy: Box::new(strategy),
        };
        self.entries.insert(index, entry);
    }

    /// `find(type)` — the first strategy for `T`.
    pub fn find<T: 'static>(&self) -> Option<Rc<dyn MarkFn<T>>> {
        let owner = TypeId::of::<T>();
        let entry = self.entries.iter().find(|entry| entry.owner == owner)?;
        entry.strategy.downcast_ref::<Rc<dyn MarkFn<T>>>().cloned()
    }

    /// `orElse(fallback)` — the first strategy for `T`, or `fallback`.
    pub fn or_else<T: 'static>(&self, fallback: Rc<dyn MarkFn<T>>) -> Rc<dyn MarkFn<T>> {
        self.find().unwrap_or(fallback)
    }

    /// How many strategies are registered.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// Notices nothing but the sign.
    fn sign() -> Rc<dyn MarkFn<i32>> {
        Rc::new(ClosureMark::new(
            |v: &i32| json!(v.signum()),
            |mark: &Value, v: &i32| *mark == json!(v.signum()),
        ))
    }

    #[test]
    fn an_encoded_mark_is_what_would_be_saved() {
        let mark: &dyn MarkFn<Vec<i32>> = &EncodedMark;
        let kept = mark.obtain_mark(&vec![1, 2]);
        assert_eq!(kept, json!([1, 2]));
        assert!(!mark.are_different(&kept, &vec![1, 2]));
        assert_eq!(mark.update_mark(&kept, &vec![1, 2]), None);
        assert_eq!(mark.update_mark(&kept, &vec![1]), Some(json!([1])));
    }

    #[test]
    fn a_shared_value_that_changes_in_place_is_noticed() {
        struct Tank {
            amount: Rc<RefCell<i32>>,
            version: Cell<i64>,
        }
        impl ContentVersion for Tank {
            fn content_version(&self) -> i64 {
                self.version.get()
            }
        }
        let tank = Tank {
            amount: Rc::default(),
            version: Cell::new(1),
        };

        // A copy of the handle would show the change as well, and look the same as ever.
        let by_content: &dyn MarkFn<RefCell<i32>> = &EncodedMark;
        let content = by_content.obtain_mark(&tank.amount);
        let version = ContentVersionMark.obtain_mark(&tank);
        assert!(!ContentVersionMark.are_different(&version, &tank));
        *tank.amount.borrow_mut() = 5;
        tank.version.set(2);
        assert!(by_content.are_different(&content, &tank.amount));
        assert_eq!(
            ContentVersionMark.update_mark(&version, &tank),
            Some(json!(2))
        );
    }

    #[test]
    fn a_closure_mark_compares_as_it_is_told() {
        let kept = sign().obtain_mark(&5);
        assert!(!sign().are_different(&kept, &900));
        assert!(sign().are_different(&kept, &-1));
    }

    #[test]
    fn the_lowest_priority_is_asked_first() {
        let mut strategies = MarkStrategies::new();
        assert!(strategies.is_empty() && strategies.find::<i32>().is_none());
        strategies.register::<i32>(Rc::new(EncodedMark), 1000);
        strategies.register(sign(), 1000);
        let marks = |strategies: &MarkStrategies| strategies.find().map(|s| s.obtain_mark(&7_i32));
        assert_eq!(marks(&strategies), Some(json!(7)), "the older of two");
        strategies.register(sign(), MarkStrategies::FIRST);
        assert_eq!(marks(&strategies), Some(json!(1)));
        assert_eq!(strategies.len(), 3);
    }

    #[test]
    fn a_type_nothing_is_registered_for_gets_the_fallback() {
        let mut strategies = MarkStrategies::new();
        strategies.register(sign(), 1000);
        assert_eq!(
            strategies.or_else(Rc::new(EncodedMark)).obtain_mark(&7_i32),
            json!(1)
        );
        assert_eq!(
            strategies.or_else(Rc::new(EncodedMark)).obtain_mark(&7_i64),
            json!(7)
        );
    }
}
