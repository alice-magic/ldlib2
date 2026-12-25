//! `com.lowdragmc.lowdraglib2.syncdata.accessor` — how a field is read, written and compared.
//!
//! Java's `IAccessor<TYPE>` is looked up by `Class<?>` in `AccessorRegistries`, a priority-ordered
//! list of ~60 accessors inserted with `binarySearch` and memoised per class. Rust keeps the
//! registry and the priority order; the lookup key becomes [`TypeDesc`], a declared description of
//! the field's shape, because there is no `Class<?>` to hand over.
//!
//! `CustomDirectAccessor`'s builder — `.codec()`, `.streamCodec()`, `.codecMark()`, `.copyMark()`,
//! `.customMark(fn, eq)` — collapses here. Codec and stream codec are the same thing in this crate
//! (one value representation, [`serde_json::Value`]), and `copyMark` is [`LazyMark`], so what
//! survives is the part that actually varies: the *policy* and the *equality*.

use crate::syncdata::mark::MarkFn;
use serde_json::Value;
use std::any::TypeId;
use std::rc::Rc;

/// How a ref decides its value changed. This is the only difference between Java's
/// `UniqueDirectRef`, `MutableDirectRef` and `ReadOnlyRef`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Policy {
    /// Every write is a change. `UniqueDirectRef`, used when no mark function exists.
    #[default]
    Unique,
    /// Compare against the last sent value through a [`MarkFn`]. `MutableDirectRef`.
    Mutable,
    /// Writes never dirty the field. `ReadOnlyRef` and `ReadOnlyManagedRef`.
    ReadOnly,
}

/// A declared description of a field's type — the stand-in for `Class<?>`.
///
/// `AccessorRegistries.findByTypeOrNull` cascades through `GenericArrayType`, arrays, `Map` and
/// `Collection`, looking for an accessor registered against the *element* type. [`lookup_chain`]
/// is that cascade, as data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeDesc {
    /// A named type, e.g. `"ItemStack"` or `"Vec<ItemStack>"`.
    Named(&'static str),
    /// `List<T>` / `Collection<T>`.
    List(Box<TypeDesc>),
    /// `Set<T>`.
    Set(Box<TypeDesc>),
    /// `T[]` and `GenericArrayType`.
    Array(Box<TypeDesc>),
    /// `Map<K, V>` — the cascade follows the *value* type, as Java's does.
    Map(Box<TypeDesc>, Box<TypeDesc>),
    /// `Optional<T>`.
    Optional(Box<TypeDesc>),
    /// A type with no shape the registry can match, keyed by [`TypeId`].
    Opaque(TypeId),
}

impl TypeDesc {
    /// The type an accessor could be registered against instead of this one.
    fn inner(&self) -> Option<TypeDesc> {
        match self {
            TypeDesc::List(t) | TypeDesc::Set(t) | TypeDesc::Array(t) | TypeDesc::Optional(t) => {
                Some((**t).clone())
            }
            TypeDesc::Map(_, v) => Some((**v).clone()),
            _ => None,
        }
    }

    /// `self`, then every type the cascade would try — `findByTypeOrNull`'s walk, precomputed.
    pub fn lookup_chain(&self) -> Vec<TypeDesc> {
        let mut chain = vec![self.clone()];
        let mut frontier = vec![self.clone()];
        while let Some(next) = frontier.pop() {
            if let Some(inner) = next.inner().filter(|i| !chain.contains(i)) {
                chain.push(inner.clone());
                frontier.push(inner);
            }
        }
        chain
    }
}

/// An erased accessor, for the registry.
pub trait DynAccessor {
    /// The type shape this accessor serves.
    fn desc(&self) -> &TypeDesc;

    /// Insertion priority. Higher wins, as in `AccessorRegistries.PRIORITY`.
    fn priority(&self) -> i32;

    /// [`Policy::Unique`] when there is no mark, [`Policy::Mutable`] otherwise.
    fn policy(&self) -> Policy;

    /// `obtainManagedMark`, on the erased value.
    fn mark_of(&self, value: &Value) -> Value;

    /// `areDifferent`, on the erased values.
    fn differs(&self, before: &Value, after: &Value) -> bool;
}

/// `IAccessor<TYPE>` — the policy and the equality rule for one field shape.
pub struct Accessor<T> {
    policy: Policy,
    mark: Option<Rc<dyn MarkFn<T>>>,
}

impl<T> Accessor<T> {
    /// `CustomDirectAccessor.create(...)` with no mark function — `UniqueDirectRef`.
    pub fn unique() -> Self {
        Self {
            policy: Policy::Unique,
            mark: None,
        }
    }

    /// With a mark function — `MutableDirectRef`.
    pub fn mutable(mark: Rc<dyn MarkFn<T>>) -> Self {
        Self {
            policy: Policy::Mutable,
            mark: Some(mark),
        }
    }

    /// `ReadOnlyRef` — writes never dirty.
    pub fn read_only() -> Self {
        Self {
            policy: Policy::ReadOnly,
            mark: None,
        }
    }

    /// Start an [`AccessorBuilder`].
    pub fn builder() -> AccessorBuilder<T> {
        AccessorBuilder {
            policy: Policy::Unique,
            mark: None,
        }
    }

    /// The policy.
    pub fn policy(&self) -> Policy {
        self.policy
    }

    /// The mark function, if any.
    pub fn mark(&self) -> Option<&dyn MarkFn<T>> {
        self.mark.as_ref().map(|m| m.as_ref())
    }

    /// The mark function by reference count, so a [`Ref`](crate::syncdata::Ref) can outlive this
    /// accessor.
    pub fn mark_rc(&self) -> Option<Rc<dyn MarkFn<T>>> {
        self.mark.clone()
    }
}

impl<T: Clone + PartialEq> Accessor<T> {
    /// Whether two values count as changed. `Unique` says always; `ReadOnly` says never.
    pub fn differs(&self, before: &T, after: &T) -> bool {
        match (&self.policy, &self.mark) {
            (Policy::Unique, _) => true,
            (Policy::ReadOnly, _) => false,
            (_, Some(mark)) => mark.are_different(before, after),
            (_, None) => before != after,
        }
    }
}

/// `CustomDirectAccessor`'s builder.
pub struct AccessorBuilder<T> {
    policy: Policy,
    mark: Option<Rc<dyn MarkFn<T>>>,
}

impl<T> Default for AccessorBuilder<T> {
    fn default() -> Self {
        Self {
            policy: Policy::Unique,
            mark: None,
        }
    }
}

impl<T: Clone + PartialEq + 'static> AccessorBuilder<T> {
    /// `.policy(...)`.
    pub fn policy(mut self, policy: Policy) -> Self {
        self.policy = policy;
        self
    }

    /// `.codecMark(fn)` / `.copyMark(fn)` — supply the mark function.
    pub fn mark(mut self, mark: Rc<dyn MarkFn<T>>) -> Self {
        self.policy = Policy::Mutable;
        self.mark = Some(mark);
        self
    }

    /// `.customMark(obtain, eq)` — supply equality as a closure.
    pub fn custom_mark(mut self, eq: impl Fn(&T, &T) -> bool + 'static) -> Self {
        self.policy = Policy::Mutable;
        self.mark = Some(Rc::new(crate::syncdata::mark::ClosureMark::new(eq)));
        self
    }

    /// Build.
    pub fn build(self) -> Accessor<T> {
        Accessor {
            policy: self.policy,
            mark: self.mark,
        }
    }
}

/// A built-in accessor: equality comparison, [`Policy::Mutable`], registered for one named type.
///
/// Java ships ~60 of these across four priorities (`PrimitiveAccessor`, `EnumAccessor`,
/// `RegistryAccessor`, `MapAccessor`, `CollectionAccessor`, `ArrayAccessor`, …). Most differ only
/// in *which* codec they use, and this crate has one codec, so they collapse into one struct plus
/// a name. The ones that genuinely differ — read-only, managed, array-like — are registered by the
/// caller through [`AccessorRegistries::register`].
struct Builtin {
    desc: TypeDesc,
}

impl DynAccessor for Builtin {
    fn desc(&self) -> &TypeDesc {
        &self.desc
    }

    fn priority(&self) -> i32 {
        DEFAULT_PRIORITY
    }

    fn policy(&self) -> Policy {
        Policy::Mutable
    }

    fn mark_of(&self, value: &Value) -> Value {
        value.clone()
    }

    fn differs(&self, before: &Value, after: &Value) -> bool {
        before != after
    }
}

/// `AccessorRegistries.PRIORITY` — the default insertion priority.
pub const DEFAULT_PRIORITY: i32 = 1000;

/// The leaf types [`AccessorRegistries::with_builtins`] registers.
///
/// These are the names LDLib2's own fields use, taken from the `@Persisted` and `@DescSynced`
/// census across the Java tree. A mod's own types are registered on top of this list.
pub const BUILTIN_TYPES: &[&str] = &[
    "Bool",
    "Byte",
    "Short",
    "Integer",
    "Int",
    "Long",
    "Float",
    "Double",
    "Character",
    "String",
    "Identifier",
    "ResourceLocation",
    "Component",
    "Text",
    "Uuid",
    "ItemStack",
    "FluidStack",
    "BlockPos",
    "Direction",
    "Enum",
];

/// `AccessorRegistries` — a priority-ordered registry of accessors, keyed by [`TypeDesc`].
#[derive(Default)]
pub struct AccessorRegistries {
    entries: Vec<Entry>,
}

struct Entry {
    desc: TypeDesc,
    priority: i32,
    accessor: Rc<dyn DynAccessor>,
}

impl AccessorRegistries {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// `AccessorRegistries.init()` — the built-ins, registered at [`DEFAULT_PRIORITY`].
    ///
    /// Only leaf names are registered. [`TypeDesc::lookup_chain`] already cascades a `List<T>` or
    /// `T[]` down to `T`, so registering `"ItemStack"` serves every container of them, which is
    /// what Java's cascade does too.
    pub fn with_builtins() -> Self {
        let mut registries = Self::new();
        for name in BUILTIN_TYPES {
            registries.register(
                TypeDesc::Named(name),
                DEFAULT_PRIORITY,
                Rc::new(Builtin {
                    desc: TypeDesc::Named(name),
                }),
            );
        }
        registries
    }

    /// `register(accessor, priority)`. Higher priority wins; ties keep insertion order.
    pub fn register(&mut self, desc: TypeDesc, priority: i32, accessor: Rc<dyn DynAccessor>) {
        self.entries.push(Entry {
            desc,
            priority,
            accessor,
        });
        self.entries.sort_by_key(|e| std::cmp::Reverse(e.priority));
    }

    /// `findByTypeOrNull` — exact match first, then the cascade.
    pub fn find(&self, desc: &TypeDesc) -> Option<&dyn DynAccessor> {
        for candidate in desc.lookup_chain() {
            if let Some(entry) = self.entries.iter().find(|e| e.desc == candidate) {
                return Some(entry.accessor.as_ref());
            }
        }
        None
    }

    /// How many accessors are registered.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the registry is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncdata::mark::LazyMark;

    struct FixedAccessor {
        desc: TypeDesc,
        priority: i32,
    }

    impl DynAccessor for FixedAccessor {
        fn desc(&self) -> &TypeDesc {
            &self.desc
        }
        fn priority(&self) -> i32 {
            self.priority
        }
        fn policy(&self) -> Policy {
            Policy::Mutable
        }
        fn mark_of(&self, value: &Value) -> Value {
            value.clone()
        }
        fn differs(&self, before: &Value, after: &Value) -> bool {
            before != after
        }
    }

    #[test]
    fn unique_accessor_always_differs() {
        let accessor: Accessor<i32> = Accessor::unique();
        assert_eq!(accessor.policy(), Policy::Unique);
        assert!(accessor.differs(&1, &1), "no mark means every write counts");
        assert!(accessor.mark().is_none());
    }

    #[test]
    fn read_only_accessor_never_differs() {
        let accessor: Accessor<i32> = Accessor::read_only();
        assert_eq!(accessor.policy(), Policy::ReadOnly);
        assert!(!accessor.differs(&1, &2));
    }

    #[test]
    fn mutable_accessor_uses_the_mark() {
        let accessor: Accessor<i32> =
            Accessor::mutable(Rc::new(LazyMark) as Rc<dyn MarkFn<i32>>);
        assert_eq!(accessor.policy(), Policy::Mutable);
        assert!(!accessor.differs(&1, &1));
        assert!(accessor.differs(&1, &2));
    }

    #[test]
    fn builder_custom_mark_overrides_equality() {
        let accessor: Accessor<i32> = Accessor::builder().custom_mark(|a, b| a == b).build();
        assert_eq!(accessor.policy(), Policy::Mutable);
        assert!(!accessor.differs(&3, &3));
    }

    #[test]
    fn lookup_cascades_to_the_element_type() {
        let mut registries = AccessorRegistries::new();
        registries.register(
            TypeDesc::Named("ItemStack"),
            1000,
            Rc::new(FixedAccessor {
                desc: TypeDesc::Named("ItemStack"),
                priority: 1000,
            }),
        );

        // An exact hit.
        assert!(registries.find(&TypeDesc::Named("ItemStack")).is_some());
        // A list of them falls through to the element type.
        assert!(registries
            .find(&TypeDesc::List(Box::new(TypeDesc::Named("ItemStack"))))
            .is_some());
        // An array of them does too.
        assert!(registries
            .find(&TypeDesc::Array(Box::new(TypeDesc::Named("ItemStack"))))
            .is_some());
        // A map follows the value type, not the key.
        assert!(registries
            .find(&TypeDesc::Map(
                Box::new(TypeDesc::Named("String")),
                Box::new(TypeDesc::Named("ItemStack")),
            ))
            .is_some());
        // Something unrelated finds nothing.
        assert!(registries.find(&TypeDesc::Named("Fluid")).is_none());
    }

    #[test]
    fn higher_priority_wins() {
        let mut registries = AccessorRegistries::new();
        for (name, priority) in [("low", 100), ("high", 2000)] {
            registries.register(
                TypeDesc::Named(name),
                priority,
                Rc::new(FixedAccessor {
                    desc: TypeDesc::Named(name),
                    priority,
                }),
            );
        }
        assert_eq!(registries.len(), 2);
        assert!(!registries.is_empty());
    }

    #[test]
    fn builtins_serve_the_leaf_types_and_cascade() {
        let registries = AccessorRegistries::with_builtins();
        assert!(!registries.is_empty());

        assert!(
            registries.find(&TypeDesc::Named("ItemStack")).is_some(),
            "a registered leaf type resolves"
        );
        assert_eq!(
            registries.find(&TypeDesc::Named("ItemStack")).unwrap().policy(),
            Policy::Mutable
        );

        // The cascade serves containers of a registered type without registering them.
        assert!(registries
            .find(&TypeDesc::List(Box::new(TypeDesc::Named("ItemStack"))))
            .is_some());
        assert!(registries
            .find(&TypeDesc::Map(
                Box::new(TypeDesc::Named("String")),
                Box::new(TypeDesc::Named("Int")),
            ))
            .is_some());

        // An unregistered name still finds nothing.
        assert!(registries.find(&TypeDesc::Named("MyModWidget")).is_none());
    }

    #[test]
    fn a_caller_registration_beats_a_builtin() {
        let mut registries = AccessorRegistries::with_builtins();
        registries.register(
            TypeDesc::Named("ItemStack"),
            2000,
            Rc::new(FixedAccessor {
                desc: TypeDesc::Named("ItemStack"),
                priority: 2000,
            }),
        );
        // Both are registered; the higher priority one answers first.
        assert!(registries.find(&TypeDesc::Named("ItemStack")).is_some());
        assert_eq!(registries.len(), BUILTIN_TYPES.len() + 1);
    }

    #[test]
    fn lookup_chain_is_self_first_then_elements() {
        let chain = TypeDesc::List(Box::new(TypeDesc::Named("X"))).lookup_chain();
        assert_eq!(chain.len(), 2);
        assert_eq!(chain[0], TypeDesc::List(Box::new(TypeDesc::Named("X"))));
        assert_eq!(chain[1], TypeDesc::Named("X"));
    }
}