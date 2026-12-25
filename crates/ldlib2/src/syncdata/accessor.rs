//! `com.lowdragmc.lowdraglib2.syncdata.accessor` and `AccessorRegistries` — how a field of some type is
//! saved, synced and compared.
//!
//! In Java that is one class per type, looked up by `Class<?>`. Of what they differ in, this is what
//! is left:
//!
//! | In Java an accessor decides | Here |
//! |---|---|
//! | the codec, and next to it a stream codec | `T`'s own `Serialize` and `Deserialize`. There is one format, and [`wire`](crate::syncdata::wire) writes it to a stream |
//! | whether the field is null | `T` is an `Option` |
//! | whether the instance in the field is kept (`isReadOnly`) | the key's `set` closure, which either replaces the value or writes into the one there is |
//! | how to make an instance for a list that got longer (`TypeFabricator`) | serde makes them |
//! | how a change is noticed | an [`Accessor`], which is a [`MarkFn`] or nothing |
//!
//! So these are gone: `IDirectAccessor`, `PrimitiveAccessor`, `EnumAccessor`, `RegistryAccessor` and
//! `CustomDirectAccessor` with its builder, `IReadOnlyAccessor` and `INBTSerializableReadOnlyAccessor`,
//! whose object is a key of its `to_value()`. `IManagedObjectAccessor` is not a way to encode a value
//! but a field with fields, which is a [`ManagedObjectKey`](crate::syncdata::ManagedObjectKey).
//!
//! **A field that is read-only in Java is not one that is not synced.** Its instance stays, and what is
//! *in* it is compared and sent like anything else. Every list and map is such a field.
//!
//! # The registry
//!
//! [`AccessorRegistries`] is for a field whose type is only known as a [`TypeDesc`], and for a mod to
//! change how a type that is not its own is compared. It works on encoded values, since it cannot name
//! the type. A container is compared part by part with the accessors of its parts, as
//! `ArrayAccessor`, `CollectionAccessor` and `MapAccessor` do, and one with a part nothing is
//! registered for is not registered either.

use crate::syncdata::mark::{EncodedMark, MarkFn};
use crate::syncdata::value::encode;
use serde::Serialize;
use serde_json::{Map, Value};
use std::any::TypeId;
use std::rc::Rc;

/// A declared description of a field's type — the stand-in for `Class<?>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeDesc {
    /// A named type, e.g. `"ItemStack"`.
    Named(&'static str),
    /// `List<T>` / `Collection<T>`.
    List(Box<TypeDesc>),
    /// `Set<T>`.
    Set(Box<TypeDesc>),
    /// `T[]` and `GenericArrayType`.
    Array(Box<TypeDesc>),
    /// `Map<K, V>`.
    Map(Box<TypeDesc>, Box<TypeDesc>),
    /// `Optional<T>`.
    Optional(Box<TypeDesc>),
    /// A type with no shape the registry can match, keyed by [`TypeId`].
    Opaque(TypeId),
}

/// `IAccessor<TYPE>` — how a field of type `T` is compared. See [the module](self) for the rest of it.
pub struct Accessor<T> {
    mark: Option<Rc<dyn MarkFn<T>>>,
}

impl<T> Accessor<T> {
    /// `CustomDirectAccessor` without a mark function — the field changed when what it would be saved
    /// as did.
    pub fn unique() -> Self {
        Self { mark: None }
    }

    /// `codecMark`, `copyMark` and `customMark` — the field changed when `mark` says so.
    pub fn marked(mark: Rc<dyn MarkFn<T>>) -> Self {
        Self { mark: Some(mark) }
    }

    /// The mark function.
    pub fn mark(&self) -> Rc<dyn MarkFn<T>>
    where
        T: Serialize + 'static,
    {
        let mark = self.mark.clone();
        mark.unwrap_or_else(|| Rc::new(EncodedMark))
    }
}

/// An accessor that does not know its type, and is given encoded values. By itself it compares those.
pub trait DynAccessor {
    /// `obtainManagedMark`. Never null for a value that is not: a null mark is that of a null.
    fn mark_of(&self, value: &Value) -> Value {
        value.clone()
    }

    /// `areDifferent`, of a mark and a value.
    fn differs(&self, mark: &Value, value: &Value) -> bool {
        mark != value
    }
}

/// `PrimitiveAccessor` and all others that compare by equality.
struct Plain;

impl DynAccessor for Plain {}

/// A value, or null, which no accessor is asked about.
struct Nullable(Rc<dyn DynAccessor>);

impl DynAccessor for Nullable {
    fn mark_of(&self, value: &Value) -> Value {
        if value.is_null() {
            return Value::Null;
        }
        self.0.mark_of(value)
    }

    fn differs(&self, mark: &Value, value: &Value) -> bool {
        if mark.is_null() || value.is_null() {
            return mark.is_null() != value.is_null();
        }
        self.0.differs(mark, value)
    }
}

/// `ArrayAccessor`, `CollectionAccessor` and `MapAccessor`. A map with text for keys is encoded as an
/// object, and its keys have to be the same ones. Any other has to be given as a list of pairs, see
/// [`field`](crate::syncdata::field).
struct Parts {
    key: Option<Nullable>,
    part: Nullable,
}

impl Parts {
    /// The accessor of the `i`th thing in one entry.
    fn at(&self, i: usize) -> &Nullable {
        self.key.as_ref().filter(|_| i == 0).unwrap_or(&self.part)
    }

    /// The things in one entry of a list: a key and a value, or the entry itself.
    fn split<'a>(&self, entry: &'a Value) -> &'a [Value] {
        match entry.as_array().filter(|_| self.key.is_some()) {
            Some(pair) => pair,
            None => std::slice::from_ref(entry),
        }
    }
}

impl DynAccessor for Parts {
    fn mark_of(&self, value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mark = |(key, part): (&String, _)| (key.clone(), self.part.mark_of(part));
                Value::Object(map.iter().map(mark).collect::<Map<_, _>>())
            }
            Value::Array(entries) => {
                let mark = |entry| {
                    let things = self.split(entry).iter().enumerate();
                    Value::Array(things.map(|(i, thing)| self.at(i).mark_of(thing)).collect())
                };
                entries.iter().map(mark).collect()
            }
            other => other.clone(),
        }
    }

    fn differs(&self, mark: &Value, value: &Value) -> bool {
        match (mark, value) {
            (Value::Object(marks), Value::Object(map)) => {
                let differs = |(key, part)| {
                    let mark = marks.get(key);
                    mark.is_none_or(|mark| self.part.differs(mark, part))
                };
                marks.len() != map.len() || map.iter().any(differs)
            }
            (Value::Array(marks), Value::Array(entries)) => {
                let differs = |(marks, entry): (&Value, _)| {
                    let (marks, things) = (marks.as_array(), self.split(entry));
                    marks.is_none_or(|marks| {
                        let pairs = marks.iter().zip(things).enumerate();
                        marks.len() != things.len() || { pairs }
                            .any(|(i, (mark, thing))| self.at(i).differs(mark, thing))
                    })
                };
                marks.len() != entries.len() || marks.iter().zip(entries).any(differs)
            }
            _ => mark != value,
        }
    }
}

/// An accessor from the registry, for a field whose type is known after all.
struct Erased(Rc<dyn DynAccessor>);

impl<T: Serialize> MarkFn<T> for Erased {
    fn obtain_mark(&self, value: &T) -> Value {
        self.0.mark_of(&encode(value))
    }

    fn are_different(&self, mark: &Value, value: &T) -> bool {
        self.0.differs(mark, &encode(value))
    }
}

/// The priority `AccessorRegistries.PRIORITY` starts out with, for common types.
pub const DEFAULT_PRIORITY: i32 = 1000;

/// `AccessorRegistries.init()` — what [`AccessorRegistries::with_builtins`] registers, and at which
/// priority. A type with two names in this crate has both.
///
/// `IManaged` at 1500 and `INBTSerializable` at 2000 are not types a value here can be of.
pub const BUILTIN_TYPES: &[(i32, &[&str])] = &[
    (
        -1,
        &[
            "Int",
            "Integer",
            "Long",
            "Float",
            "Double",
            "Bool",
            "Byte",
            "Short",
            "Character",
            "String",
            "Enum",
        ],
    ),
    (
        100,
        &[
            "Block",
            "Item",
            "Fluid",
            "EntityType",
            "BlockEntityType",
            "Uuid",
            "BlockState",
            "UIEvent",
            "Position",
            "Size",
            "Pivot",
            "LengthPercent",
            "Translate2D",
            "Range",
            "HDRColor",
            "ResourceLocation",
            "Identifier",
        ],
    ),
    (
        DEFAULT_PRIORITY,
        &[
            "Number",
            "Vec2",
            "Vec3",
            "Vec4",
            "DVec2",
            "DVec3",
            "DVec4",
            "IVec2",
            "IVec3",
            "Quat",
            "Aabb",
            "BlockPos",
            "ChunkPos",
            "Direction",
            "FluidStack",
            "ItemStack",
            "IGuiTexture",
            "IRenderer",
            "RecipeHolder",
            "Recipe",
            "IResourcePath",
            "UITemplate",
            "Ingredient",
            "FluidIngredient",
            "SizedIngredient",
            "SizedFluidIngredient",
        ],
    ),
    (
        2000,
        &["Tag", "CompoundTag", "ListTag", "Component", "Text"],
    ),
];

/// `AccessorRegistries` — which accessor is for which [`TypeDesc`].
#[derive(Default)]
pub struct AccessorRegistries {
    /// The one to ask first is first.
    entries: Vec<Entry>,
}

struct Entry {
    desc: TypeDesc,
    priority: i32,
    accessor: Rc<dyn DynAccessor>,
}

impl AccessorRegistries {
    /// Without any accessor.
    pub fn new() -> Self {
        Self::default()
    }

    /// `AccessorRegistries.init()` — with the [`BUILTIN_TYPES`].
    pub fn with_builtins() -> Self {
        let mut registries = Self::new();
        for (priority, names) in BUILTIN_TYPES {
            for name in *names {
                registries.register(TypeDesc::Named(name), *priority, Rc::new(Plain));
            }
        }
        registries
    }

    /// `registerAccessor(accessor, priority)`. Lower priorities are asked first. Of two that are equal
    /// it is the later one, which Java's binary search puts in front of the other.
    pub fn register(&mut self, desc: TypeDesc, priority: i32, accessor: Rc<dyn DynAccessor>) {
        let index = self.entries.partition_point(|e| e.priority < priority);
        let entry = Entry {
            desc,
            priority,
            accessor,
        };
        self.entries.insert(index, entry);
    }

    /// `findByTypeOrNull` — the accessor registered for `desc`, or for a container one made of those of
    /// its parts. `None` when there is none, or one of the parts has none.
    pub fn find(&self, desc: &TypeDesc) -> Option<Rc<dyn DynAccessor>> {
        if let Some(entry) = self.entries.iter().find(|entry| entry.desc == *desc) {
            return Some(Rc::clone(&entry.accessor));
        }
        let find = |desc| self.find(desc).map(Nullable);
        Some(match desc {
            TypeDesc::Named(_) | TypeDesc::Opaque(_) => return None,
            TypeDesc::Optional(inner) => Rc::new(find(inner)?),
            TypeDesc::List(part) | TypeDesc::Set(part) | TypeDesc::Array(part) => Rc::new(Parts {
                key: None,
                part: find(part)?,
            }),
            TypeDesc::Map(key, value) => Rc::new(Parts {
                key: Some(find(key)?),
                part: find(value)?,
            }),
        })
    }

    /// `ManagedKey.getFieldAccessor` — [`find`](Self::find), for a [`ManagedKey`] of type `T`. Java
    /// throws when nothing is registered, once the holder is made.
    ///
    /// [`ManagedKey`]: crate::syncdata::ManagedKey
    pub fn accessor<T: Serialize>(&self, desc: &TypeDesc) -> Option<Accessor<T>> {
        let found = self.find(desc)?;
        Some(Accessor::marked(Rc::new(Erased(found))))
    }

    /// How many accessors are registered.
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
    use serde_json::json;
    use std::collections::BTreeMap;

    /// Compares stacks by their id, and does not care how many there are.
    struct ById;

    impl DynAccessor for ById {
        fn mark_of(&self, value: &Value) -> Value {
            value["id"].clone()
        }

        fn differs(&self, mark: &Value, value: &Value) -> bool {
            *mark != value["id"]
        }
    }

    const STACK: TypeDesc = TypeDesc::Named("ItemStack");
    const STRING: TypeDesc = TypeDesc::Named("String");

    fn list(of: TypeDesc) -> TypeDesc {
        TypeDesc::List(Box::new(of))
    }

    fn map(key: TypeDesc, value: TypeDesc) -> TypeDesc {
        TypeDesc::Map(Box::new(key), Box::new(value))
    }

    fn by_id() -> AccessorRegistries {
        let mut registries = AccessorRegistries::with_builtins();
        registries.register(STACK, DEFAULT_PRIORITY, Rc::new(ById));
        registries
    }

    fn stack(id: &str, count: i32) -> Value {
        json!({"id": id, "count": count})
    }

    /// Whether `after` counts as another value than `before`.
    fn differs(desc: &TypeDesc, before: &Value, after: &Value) -> bool {
        let accessor = by_id().find(desc).expect("it is registered");
        let mark = accessor.mark_of(before);
        assert!(!accessor.differs(&mark, before), "{before} is itself");
        accessor.differs(&mark, after)
    }

    #[test]
    fn without_a_mark_a_field_is_compared_by_what_is_saved() {
        let mark = Accessor::<i32>::unique().mark();
        let kept = mark.obtain_mark(&1);
        assert!(!mark.are_different(&kept, &1));
        assert!(mark.are_different(&kept, &2));
    }

    #[test]
    fn the_lowest_priority_is_asked_first_and_then_the_latest() {
        let is_by_id = |registries: &AccessorRegistries| {
            let accessor = registries.find(&STACK).unwrap();
            accessor.mark_of(&stack("a", 1)) == json!("a")
        };
        let mut registries = AccessorRegistries::with_builtins();
        assert!(!is_by_id(&registries));
        registries.register(STACK, 2000, Rc::new(ById));
        assert!(
            !is_by_id(&registries),
            "2000 is for what nothing else takes"
        );
        registries.register(STACK, DEFAULT_PRIORITY, Rc::new(ById));
        assert!(is_by_id(&registries), "or no mod could change a builtin");
        registries.register(STACK, -1, Rc::new(Plain));
        assert!(!is_by_id(&registries));
    }

    #[test]
    fn a_container_is_compared_part_by_part() {
        let two = json!([stack("a", 1), stack("b", 1)]);
        for desc in [list(STACK), TypeDesc::Array(Box::new(STACK))] {
            assert!(!differs(
                &desc,
                &two,
                &json!([stack("a", 9), stack("b", 1)])
            ));
            assert!(differs(&desc, &two, &json!([stack("a", 1), stack("c", 1)])));
            assert!(differs(&desc, &two, &json!([stack("a", 1)])), "shorter");
            assert!(differs(&desc, &two, &json!([stack("a", 1), null])));
        }
        let nested = list(list(STACK));
        assert!(!differs(
            &nested,
            &json!([two]),
            &json!([[stack("a", 2), stack("b", 2)]])
        ));
        assert!(differs(&nested, &json!([two]), &json!([[stack("a", 2)]])));

        let optional = TypeDesc::Optional(Box::new(STACK));
        assert!(!differs(&optional, &json!(null), &json!(null)));
        assert!(differs(&optional, &json!(null), &stack("a", 1)));
        assert!(differs(&optional, &stack("a", 1), &json!(null)));
    }

    #[test]
    fn a_map_is_compared_by_its_keys_and_values() {
        let desc = map(STRING, STACK);
        let before = json!({"x": stack("a", 1)});
        assert!(!differs(&desc, &before, &json!({"x": stack("a", 2)})));
        assert!(differs(&desc, &before, &json!({"x": stack("b", 1)})));
        assert!(differs(&desc, &before, &json!({"y": stack("a", 1)})));
        assert!(differs(&desc, &before, &json!({})));

        // One whose keys are not text is a list of pairs.
        let desc = map(STACK, STRING);
        let before = json!([[stack("a", 1), "x"]]);
        assert!(!differs(&desc, &before, &json!([[stack("a", 2), "x"]])));
        assert!(differs(&desc, &before, &json!([[stack("b", 1), "x"]])));
        assert!(differs(&desc, &before, &json!([[stack("a", 1), "y"]])));
    }

    #[test]
    fn a_type_nothing_is_registered_for_has_no_accessor() {
        let registries = AccessorRegistries::with_builtins();
        let unknown = || TypeDesc::Named("MyModWidget");
        for desc in [
            unknown(),
            list(unknown()),
            list(list(unknown())),
            map(STRING, unknown()),
            map(unknown(), STRING),
            TypeDesc::Optional(Box::new(unknown())),
            TypeDesc::Opaque(TypeId::of::<u8>()),
        ] {
            assert!(registries.find(&desc).is_none(), "{desc:?}");
            assert!(registries.accessor::<Value>(&desc).is_none(), "{desc:?}");
        }
        assert!(AccessorRegistries::new().find(&STACK).is_none());
        assert!(AccessorRegistries::new().is_empty());
    }

    #[test]
    fn a_registered_accessor_serves_a_field_of_a_known_type() {
        let accessor = by_id().accessor::<BTreeMap<String, Value>>(&map(STRING, STACK));
        let mark = accessor.unwrap().mark();
        let of = |id, count| BTreeMap::from([("x".to_string(), stack(id, count))]);
        let kept = mark.obtain_mark(&of("a", 1));
        assert!(!mark.are_different(&kept, &of("a", 2)));
        assert!(mark.are_different(&kept, &of("b", 1)));
    }
}
