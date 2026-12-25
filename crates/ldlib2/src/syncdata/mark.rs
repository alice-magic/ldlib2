//! `com.lowdragmc.lowdraglib2.syncdata.mark` — deciding whether a value changed.
//!
//! Java asks a field's mark function three questions: what is this value's *mark* (a cheap
//! stand-in for it), are two values different, and given an old and a new value what should the
//! mark become. [`MarkFn`] is that triple.
//!
//! # The deviation
//!
//! `IMarkFunction<TYPE, MARK>` lets the mark be a *different* type from the value — a
//! `ContentVersionStrategy` marks an `IContentVersion` with a `Long`. Here the mark has the value's
//! own type. Rust has no `Object` to erase into, and every mark target in this library either is
//! cheap to clone or compares by [`ContentVersion`](crate::syncdata::ContentVersion), so marking
//! with a clone costs the same and answers the same question. Recorded as a deviation because it
//! is one.
//!
//! [`MarkStrategies`] is the priority registry that picks a strategy for a type. Java keys it by
//! `Class<?>`; here it is keyed by [`std::any::TypeId`], which is the same idea with the runtime
//! class replaced by the compile-time one.

use std::any::TypeId;
use std::rc::Rc;
use serde_json::Value;

/// `IMarkFunction<TYPE, MARK>`, with the mark collapsed to the value's own type.
pub trait MarkFn<T: Clone> {
    /// `obtainManagedMark` — a cheap stand-in for `value`.
    fn obtain_mark(&self, value: &T) -> T;

    /// `areDifferent`.
    fn are_different(&self, before: &T, after: &T) -> bool;

    /// `updateMark`. Returns `None` exactly when [`are_different`](MarkFn::are_different) is
    /// false, which is the contract Java's javadoc insists on.
    fn update_mark(&self, before: &T, after: &T) -> Option<T> {
        if self.are_different(before, after) {
            Some(self.obtain_mark(after))
        } else {
            None
        }
    }
}

/// `IMarkFunction.LAZY` — the identity default. A value is different when it is not equal.
#[derive(Debug, Clone, Copy, Default)]
pub struct LazyMark;

impl<T: Clone + PartialEq> MarkFn<T> for LazyMark {
    fn obtain_mark(&self, value: &T) -> T {
        value.clone()
    }

    fn are_different(&self, before: &T, after: &T) -> bool {
        before != after
    }
}

/// `ContentVersionStrategy` — compare by [`ContentVersion`] instead of by value.
///
/// This is the strategy the javadoc cares about: a handed-out object that others mutate must be
/// noticed, and a version counter is the only way to notice it without comparing the whole thing.
#[derive(Debug, Clone, Copy, Default)]
pub struct ContentVersionMark;

impl<T: Clone + crate::syncdata::ContentVersion> MarkFn<T> for ContentVersionMark {
    fn obtain_mark(&self, value: &T) -> T {
        value.clone()
    }

    fn are_different(&self, before: &T, after: &T) -> bool {
        before.content_version() != after.content_version()
    }
}

/// An equality rule supplied as a closure.
pub type EqFn<T> = Rc<dyn Fn(&T, &T) -> bool>;

/// A mark function built from closures — `CustomDirectAccessor.customMark(fn, eq)`.
pub struct ClosureMark<T> {
    eq: EqFn<T>,
}

impl<T> ClosureMark<T> {
    /// `eq` returns true when the two values are the *same*.
    pub fn new(eq: impl Fn(&T, &T) -> bool + 'static) -> Self {
        Self { eq: Rc::new(eq) }
    }
}

impl<T: Clone> MarkFn<T> for ClosureMark<T> {
    fn obtain_mark(&self, value: &T) -> T {
        value.clone()
    }

    fn are_different(&self, before: &T, after: &T) -> bool {
        !(self.eq)(before, after)
    }
}

/// An erased mark strategy, for the registry.
pub trait DynMark {
    /// The strategy's name, used to tag marks produced by [`WithFallback`].
    fn name(&self) -> &'static str;

    /// `obtainManagedMark`, on the erased value.
    fn obtain_mark(&self, value: &Value) -> Value;

    /// `areDifferent`, on the erased values.
    fn are_different(&self, before: &Value, after: &Value) -> bool;
}

/// `MarkStrategies` — a priority-ordered registry of mark strategies.
///
/// Java keeps one static instance and inserts by priority with `binarySearch`. Same order, same
/// insertion; the registry is passed around explicitly rather than held in a static, because a
/// static would need a lock and this library is single-threaded.
#[derive(Default)]
pub struct MarkStrategies {
    entries: Vec<Entry>,
}

struct Entry {
    owner: TypeId,
    priority: i32,
    strategy: Rc<dyn DynMark>,
}

impl MarkStrategies {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// `register(strategy, priority)`. Higher priority wins; ties keep insertion order.
    pub fn register(&mut self, owner: TypeId, priority: i32, strategy: Rc<dyn DynMark>) {
        self.entries.push(Entry {
            owner,
            priority,
            strategy,
        });
        self.entries.sort_by_key(|e| std::cmp::Reverse(e.priority));
    }

    /// `find(type)` — the highest-priority strategy registered for `owner`.
    pub fn find(&self, owner: TypeId) -> Option<&dyn DynMark> {
        self.entries
            .iter()
            .find(|e| e.owner == owner)
            .map(|e| e.strategy.as_ref())
    }

    /// `orElse(fallback)` — fall back to `fallback` when nothing is registered.
    pub fn or_else(self, fallback: Rc<dyn DynMark>) -> WithFallback {
        WithFallback {
            registry: self,
            fallback,
        }
    }

    /// How many strategies are registered.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the registry is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// `MarkStrategies.WithFallback` — a registry plus the strategy to use when it has nothing.
pub struct WithFallback {
    registry: MarkStrategies,
    fallback: Rc<dyn DynMark>,
}

impl WithFallback {
    /// Look up `owner`, falling back when unregistered.
    pub fn find(&self, owner: TypeId) -> &dyn DynMark {
        self.registry
            .find(owner)
            .unwrap_or(self.fallback.as_ref())
    }

    /// `Marked(by, mark)` — the strategy that answered, and its mark.
    pub fn marked(&self, owner: TypeId, value: &Value) -> Marked {
        let strategy = self.find(owner);
        Marked {
            by: strategy.name().to_string(),
            mark: strategy.obtain_mark(value),
        }
    }
}

/// `MarkStrategies.Marked` — a mark together with the strategy that produced it.
#[derive(Debug, Clone)]
pub struct Marked {
    /// The strategy's name.
    pub by: String,
    /// The mark itself.
    pub mark: Value,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lazy_mark_is_equality() {
        assert!(!LazyMark.are_different(&1, &1));
        assert!(LazyMark.are_different(&1, &2));
        assert_eq!(LazyMark.obtain_mark(&"x"), "x");
        assert!(LazyMark.update_mark(&1, &1).is_none());
        assert_eq!(LazyMark.update_mark(&1, &2), Some(2));
    }

    #[test]
    fn content_version_mark_ignores_equal_versions() {
        #[derive(Clone)]
        struct Versioned(i64);
        impl crate::syncdata::ContentVersion for Versioned {
            fn content_version(&self) -> i64 {
                self.0
            }
        }

        let a = Versioned(1);
        let b = Versioned(1);
        let c = Versioned(2);
        assert!(!ContentVersionMark.are_different(&a, &b));
        assert!(ContentVersionMark.are_different(&a, &c));
    }

    #[test]
    fn closure_mark_uses_the_given_equality() {
        // Only the id matters, so two values with the same id are "the same".
        let mark = ClosureMark::new(|a: &i64, b: &i64| a == b);
        assert!(!mark.are_different(&5, &5));
        assert!(mark.are_different(&5, &6));
    }

    #[test]
    fn higher_priority_wins() {
        struct Low;
        impl DynMark for Low {
            fn name(&self) -> &'static str {
                "low"
            }
            fn obtain_mark(&self, value: &Value) -> Value {
                value.clone()
            }
            fn are_different(&self, a: &Value, b: &Value) -> bool {
                a != b
            }
        }
        struct High;
        impl DynMark for High {
            fn name(&self) -> &'static str {
                "high"
            }
            fn obtain_mark(&self, value: &Value) -> Value {
                value.clone()
            }
            fn are_different(&self, _a: &Value, _b: &Value) -> bool {
                false
            }
        }

        let owner = TypeId::of::<i32>();
        let mut strategies = MarkStrategies::new();
        strategies.register(owner, 1000, Rc::new(High));
        strategies.register(owner, -1, Rc::new(Low));
        assert_eq!(strategies.find(owner).unwrap().name(), "high");

        let with_fallback = strategies.or_else(Rc::new(Low));
        assert_eq!(with_fallback.find(owner).name(), "high");
        assert_eq!(
            with_fallback.marked(owner, &json!(7)).by,
            "high",
            "orElse must report the strategy that answered"
        );
    }

    #[test]
    fn or_else_falls_back_when_unregistered() {
        struct Only;
        impl DynMark for Only {
            fn name(&self) -> &'static str {
                "only"
            }
            fn obtain_mark(&self, value: &Value) -> Value {
                value.clone()
            }
            fn are_different(&self, a: &Value, b: &Value) -> bool {
                a != b
            }
        }

        let with_fallback = MarkStrategies::new().or_else(Rc::new(Only));
        assert_eq!(with_fallback.find(TypeId::of::<u8>()).name(), "only");
        assert_eq!(
            with_fallback.marked(TypeId::of::<u8>(), &json!("v")).mark,
            json!("v")
        );
    }
}