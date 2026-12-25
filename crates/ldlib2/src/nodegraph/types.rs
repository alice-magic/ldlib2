//! `constant/`, and what it needs of `api/type` — the values written into a node's ports.
//!
//! # Types
//!
//! A `TypeHandle` is a string that Java looks up in seven static maps, or failing that with
//! `Class.forName`. The maps are one [`TypeHandles`] that a [`Graph`](super::Graph) owns, and a type
//! nobody registered is simply unknown. What a type *is* stays a [`TypeDesc`], and whether one goes
//! into another is asked of [`TypeUtils`].
//!
//! # Constants
//!
//! A [`Constant`] is Java's `TypeConstant`. `SubPortCustomConstant`, the other subclass, read and
//! wrote through two closures; that is a [`SubPortLens`](super::SubPortLens) on the port.
//!
//! - **The value** is a [`Value`], so any value can be saved, and `TypeConstant`'s warnings about a
//!   type without an accessor have nothing left to be about. Whether a value *fits* its type is what
//!   the configurator's editor for that type says. The same check runs when it is typed in.
//! - **The codec** changes the saved form, as in Java, and is how a port refuses values its type
//!   would allow.
//! - **The listeners** are gone. The one the model installs redefines a node when an option changes,
//!   and [`GraphModel::set_port_value`](super::GraphModel::set_port_value) does that itself.
//!
//! # Reading one back
//!
//! Java decodes every constant twice: once on load, knowing only the type, and again when the node is
//! defined and the port's own codec and default are known. Here the saved form waits until the
//! definition asks for it, and `Constant::restored` reads it once with all of that at hand. The
//! outcomes are Java's: the port's codec goes first, a value saved before the port had one is read as
//! its type would, the default is always the definition's, and a value nothing can read leaves
//! [`read_failed`](Constant::read_failed) set.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::configurator::core::{Binding, ColorMode, Configurable};
use crate::configurator::parser::ConfiguratorAccessors;
use crate::math::hdr_color::HDRColor;
use crate::syncdata::TypeDesc;
use crate::utils::types::TypeUtils;

/// `TypeHandle` — a type, by the name a save gives it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TypeHandle(Cow<'static, str>);

/// `TypeHandles`. Java's Minecraft types are for a mod to register.
impl TypeHandle {
    /// `UNKNOWN`.
    pub const UNKNOWN: Self = Self::of("UNKNOWN");
    /// `MISSING`.
    pub const MISSING: Self = Self::of("MISSING_TYPE");
    /// `MISSING_PORT`.
    pub const MISSING_PORT: Self = Self::of("MISSING_PORT");
    /// `EXECUTION_FLOW` — carries no value, only the turn.
    pub const EXECUTION_FLOW: Self = Self::of("EXECUTION_FLOW");
    /// `SUBGRAPH`.
    pub const SUBGRAPH: Self = Self::of("SUBGRAPH");
    /// `VOID`.
    pub const VOID: Self = Self::of("Void");
    /// `OBJECT` — takes any value.
    pub const OBJECT: Self = Self::of("Object");
    /// `BOOL`.
    pub const BOOL: Self = Self::of("Bool");
    /// `INT`.
    pub const INT: Self = Self::of("Int");
    /// `LONG`.
    pub const LONG: Self = Self::of("Long");
    /// `FLOAT`.
    pub const FLOAT: Self = Self::of("Float");
    /// `DOUBLE`.
    pub const DOUBLE: Self = Self::of("Double");
    /// `STRING`.
    pub const STRING: Self = Self::of("String");
    /// `COLOR` — an `i32` that is a packed ARGB colour.
    pub const COLOR: Self = Self::of("COLOR");
    /// `HDR_COLOR`.
    pub const HDR_COLOR: Self = Self::of("HDR_COLOR");

    /// `create`, for a name known when compiling.
    pub const fn of(identification: &'static str) -> Self {
        Self(Cow::Borrowed(identification))
    }

    /// `create`.
    pub fn new(identification: impl Into<String>) -> Self {
        Self(Cow::Owned(identification.into()))
    }

    /// `getIdentification`.
    pub fn identification(&self) -> &str {
        &self.0
    }

    /// Whether a value of this type exists. The rest are signs, and a port of one holds nothing.
    pub fn has_values(&self) -> bool {
        const SIGNS: [TypeHandle; 6] = [
            TypeHandle::UNKNOWN,
            TypeHandle::MISSING,
            TypeHandle::MISSING_PORT,
            TypeHandle::EXECUTION_FLOW,
            TypeHandle::SUBGRAPH,
            TypeHandle::VOID,
        ];
        !SIGNS.contains(self)
    }
}

impl fmt::Display for TypeHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Turns a value into its saved form or back, or refuses it.
type Coding = Rc<dyn Fn(&Value) -> Option<Value>>;

/// A `Codec<?>` over values.
#[derive(Clone)]
pub struct ValueCodec {
    encode: Coding,
    decode: Coding,
}

impl ValueCodec {
    /// From its two halves. Either may refuse a value with `None`.
    pub fn new(
        encode: impl Fn(&Value) -> Option<Value> + 'static,
        decode: impl Fn(&Value) -> Option<Value> + 'static,
    ) -> Self {
        Self {
            encode: Rc::new(encode),
            decode: Rc::new(decode),
        }
    }

    /// `encodeStart`.
    pub fn encode(&self, value: &Value) -> Option<Value> {
        (self.encode)(value)
    }

    /// `parse`.
    pub fn decode(&self, saved: &Value) -> Option<Value> {
        (self.decode)(saved)
    }

    /// `TypeConstant.codecRejection`, the other way around: whether `value` can be written and read
    /// back. Both, since a codec may check either way.
    pub fn takes(&self, value: &Value) -> bool {
        self.encode(value)
            .is_some_and(|saved| self.decode(&saved).is_some())
    }
}

/// What the static maps of `TypeHandleHelpers` say about one type.
#[derive(Clone)]
pub struct TypeInfo {
    /// `resolve` — the type itself.
    pub desc: TypeDesc,
    /// `getFriendlyName`.
    pub friendly_name: String,
    /// `getDefaultValue`. Null when a value of this type cannot be made up.
    pub default: Value,
    /// `getCustomCodec`.
    pub codec: Option<ValueCodec>,
    /// `resolveConfigurable`, as the annotations a field of this type would carry.
    pub configurable: Configurable,
}

impl TypeInfo {
    /// A type with a default and nothing else special about it.
    pub fn new(desc: TypeDesc, friendly_name: impl Into<String>, default: Value) -> Self {
        Self {
            desc,
            friendly_name: friendly_name.into(),
            default,
            codec: None,
            configurable: Configurable::default(),
        }
    }
}

/// Whether a value of the second type is one of the first.
type Subtype = Rc<dyn Fn(&TypeDesc, &TypeDesc) -> bool>;

/// `TypeHandleHelpers` — the types a graph knows.
#[derive(Clone)]
pub struct TypeHandles {
    types: BTreeMap<TypeHandle, TypeInfo>,
    is_subtype: Subtype,
    editors: ConfiguratorAccessors,
}

const OBJECT: TypeDesc = TypeDesc::Named("Object");

impl TypeHandles {
    /// With the types of Java's `TypeHandles` that are not Minecraft's.
    pub fn with_builtins() -> Self {
        let mut types = Self {
            types: BTreeMap::new(),
            is_subtype: Rc::new(|target, _| *target == OBJECT),
            editors: ConfiguratorAccessors::with_builtins(),
        };
        let named =
            |name, friendly: &str, default| TypeInfo::new(TypeDesc::Named(name), friendly, default);
        let color = |mut info: TypeInfo| {
            info.configurable.color = Some(ColorMode::Color);
            info
        };
        let white = serde_json::to_value(HDRColor::white()).unwrap_or_default();
        for (handle, info) in [
            (TypeHandle::OBJECT, named("Object", "Object", Value::Null)),
            (TypeHandle::BOOL, named("Bool", "bool", json!(false))),
            (TypeHandle::INT, named("Int", "int", json!(0))),
            (TypeHandle::LONG, named("Long", "long", json!(0))),
            (TypeHandle::FLOAT, named("Float", "float", json!(0.0))),
            (TypeHandle::DOUBLE, named("Double", "double", json!(0.0))),
            (TypeHandle::STRING, named("String", "string", json!(""))),
            (TypeHandle::COLOR, color(named("Int", "Color", json!(-1)))),
            (TypeHandle::HDR_COLOR, named("HDRColor", "HDR Color", white)),
        ] {
            types.register(handle, info);
        }
        types
    }

    /// `customType`, `fromType` and the setters. False, with nothing changed, when the name is taken.
    pub fn register(&mut self, handle: TypeHandle, info: TypeInfo) -> bool {
        if !handle.has_values() || self.types.contains_key(&handle) {
            return false;
        }
        self.types.insert(handle, info);
        true
    }

    /// Declare which types are subtypes of which, for [`TypeUtils::is_assignable_from`]. It is asked
    /// `(target, source)`. Everything goes into an `Object` without being declared.
    pub fn set_subtypes(&mut self, is_subtype: impl Fn(&TypeDesc, &TypeDesc) -> bool + 'static) {
        self.is_subtype =
            Rc::new(move |target, source| *target == OBJECT || is_subtype(target, source));
    }

    /// Edit, and check, the types with other accessors than the built-in ones.
    pub fn set_editors(&mut self, editors: ConfiguratorAccessors) {
        self.editors = editors;
    }

    /// The accessors that edit the types.
    pub fn editors(&self) -> &ConfiguratorAccessors {
        &self.editors
    }

    /// What is known about a type.
    pub fn get(&self, handle: &TypeHandle) -> Option<&TypeInfo> {
        self.types.get(handle)
    }

    /// `getFriendlyName`.
    pub fn friendly_name<'a>(&'a self, handle: &'a TypeHandle) -> &'a str {
        match self.get(handle) {
            Some(info) => &info.friendly_name,
            None => handle.identification(),
        }
    }

    /// `getDefaultValue`, null when there is none.
    pub fn default_value(&self, handle: &TypeHandle) -> Value {
        self.get(handle).map_or(Value::Null, |i| i.default.clone())
    }

    /// `canAuthorLiteral` — whether a constant of this type would hold anything.
    pub fn can_author_literal(&self, handle: &TypeHandle) -> bool {
        !self.default_value(handle).is_null()
    }

    /// `isAssignableFrom` — whether a `source` goes where a `target` is expected.
    ///
    /// **Deviation.** `TypeHandle.isAssignableFrom` resolves *itself* on both sides, so in Java it is
    /// always true, and only `CustomGraphModelImpl` asks properly. Two names nobody registered also
    /// both resolve to `Unknown` there, and fit each other. Here a type that is not known fits itself.
    pub fn is_assignable(&self, target: &TypeHandle, source: &TypeHandle) -> bool {
        if target == source {
            return true;
        }
        match (self.get(target), self.get(source)) {
            (Some(target), Some(source)) => {
                TypeUtils::is_assignable_from(&target.desc, &source.desc, &*self.is_subtype)
            }
            _ => false,
        }
    }

    /// `trySetValue`'s check — `value` as a `handle` holds it, or `None` when it cannot.
    ///
    /// A number is cut to the type's precision. Null is held by a type that has no default to offer.
    pub fn hold(&self, handle: &TypeHandle, value: &Value) -> Option<Value> {
        let Some(info) = self.get(handle) else {
            return Some(value.clone());
        };
        if value.is_null() {
            return info.default.is_null().then_some(Value::Null);
        }
        let Some(editor) = self.editors.find_by_type(&info.desc) else {
            return Some(value.clone());
        };
        // Through the row and not only its editor: a vector's is checked by what it writes to.
        let held = Rc::new(RefCell::new(Value::Null));
        let (read, write) = (Rc::clone(&held), Rc::clone(&held));
        let binding = Binding::new(
            move || read.borrow().clone(),
            move |value| {
                write.replace(value);
            },
        );
        let row = editor.create("", binding, &info.configurable);
        row.as_value()?.edit(value.clone());
        let held = held.take();
        (!held.is_null()).then_some(held)
    }

    /// Whether there is a codec or an editor to tell what a value of this type is and what is not.
    fn can_tell(&self, handle: &TypeHandle) -> bool {
        self.get(handle).is_some_and(|info| {
            info.codec.is_some() || self.editors.find_by_type(&info.desc).is_some()
        })
    }

    /// The saved form of a `handle` as its own codec or editor reads it.
    pub fn read(&self, handle: &TypeHandle, saved: &Value) -> Option<Value> {
        match self.get(handle).and_then(|info| info.codec.as_ref()) {
            Some(codec) => codec.decode(saved),
            None => self.hold(handle, saved),
        }
    }
}

/// `Constant` and `TypeConstant`.
#[derive(Clone)]
pub struct Constant {
    /// `typeHandle`.
    pub type_handle: TypeHandle,
    /// `value`, null for none.
    pub value: Value,
    /// `defaultValue`, null for none.
    pub default: Value,
    /// `customCodec`.
    pub codec: Option<ValueCodec>,
    /// `serializationEnabled` — whether the value is saved. The type always is.
    pub serialized: bool,
    /// `deserializeFailed` — the save had a value that could not be read, and the default stands in.
    pub read_failed: bool,
}

/// Whether they hold the same. Two closures cannot be compared, so the codec is left out.
impl PartialEq for Constant {
    fn eq(&self, other: &Self) -> bool {
        self.type_handle == other.type_handle
            && self.value == other.value
            && self.default == other.default
            && self.serialized == other.serialized
    }
}

impl fmt::Debug for Constant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Constant({}: {})", self.type_handle, self.value)
    }
}

impl Constant {
    /// `init` — holding the type's default.
    pub fn new(type_handle: TypeHandle, types: &TypeHandles) -> Self {
        let default = types.default_value(&type_handle);
        Self {
            codec: types.get(&type_handle).and_then(|i| i.codec.clone()),
            value: default.clone(),
            default,
            serialized: true,
            read_failed: false,
            type_handle,
        }
    }

    /// `setDefaultValue` and `setValue` together, as the builders and `createVariable` do. A null
    /// changes nothing.
    pub fn with_default(mut self, default: Value) -> Self {
        if !default.is_null() {
            self.value = default.clone();
            self.default = default;
        }
        self
    }

    /// `trySetValue`. False, with nothing changed, when the type cannot hold it.
    pub fn try_set(&mut self, value: &Value, types: &TypeHandles) -> bool {
        let Some(held) = types.hold(&self.type_handle, value) else {
            return false;
        };
        self.value = held;
        self.read_failed = false;
        true
    }

    /// `serializeConstant`. A value its codec refuses is left out, and one it made something else of is
    /// marked as such.
    pub fn save(&self) -> Value {
        let mut out = Map::new();
        out.insert("type".into(), json!(self.type_handle));
        if self.serialized {
            for (key, value) in [("value", &self.value), ("defaultValue", &self.default)] {
                if let Some(saved) = self.encode(value) {
                    if saved != *value {
                        out.insert(ENCODED.into(), json!(true));
                    }
                    out.insert(key.into(), saved);
                }
            }
        }
        Value::Object(out)
    }

    fn encode(&self, value: &Value) -> Option<Value> {
        match &self.codec {
            _ if value.is_null() => None,
            Some(codec) => codec.encode(value),
            None => Some(value.clone()),
        }
    }

    /// `deserializeConstant` — for a constant that is no port's, whose type is all there is to go by.
    /// `None` when the save does not say the type.
    pub fn load(saved: &Value, types: &TypeHandles) -> Option<Self> {
        let type_handle = saved_type(saved)?;
        // Of a type nobody knows it is kept as it is, for when somebody does.
        let is_lost = is_encoded(saved)
            && types.get(&type_handle).is_some()
            && !types.can_tell(&type_handle);
        let mut constant = Self::new(type_handle, types);
        for key in ["defaultValue", "value"] {
            let Some(saved) = saved.get(key) else {
                continue;
            };
            let read = types.read(&constant.type_handle, saved);
            match read.filter(|_| !is_lost) {
                Some(value) if key == "value" => constant.value = value,
                Some(value) => constant.default = value,
                None => constant.read_failed = true,
            }
        }
        Some(constant)
    }

    /// `updateConstantForInput` on load — this constant, fresh from its port's definition, with the
    /// value `saved` has for it. `adapt` is `GraphModel.adaptConstantValue`.
    pub(super) fn restored(
        mut self,
        saved: &Value,
        types: &TypeHandles,
        adapt: &dyn Fn(&Value) -> Option<Value>,
    ) -> Self {
        let (Some(from), Some(raw)) = (saved_type(saved), saved.get("value")) else {
            return self;
        };
        if !self.serialized {
            return self;
        }
        // With nobody to refuse it, what a codec wrote that is gone would pass for a value.
        let is_lost = is_encoded(saved) && !types.can_tell(&from);
        let by_type = || types.read(&from, raw).filter(|_| !is_lost);
        if !types.is_assignable(&from, &self.type_handle) {
            if let Some(value) = by_type() {
                self.convert(&value, types, adapt);
            }
            return self;
        }
        let decoded = self.codec.as_ref().and_then(|codec| codec.decode(raw));
        let reading = decoded.or_else(|| {
            let value = by_type()?;
            let accepted = self.codec.as_ref().is_none_or(|codec| codec.takes(&value));
            accepted.then_some(value)
        });
        match reading {
            Some(value) if from == self.type_handle => self.value = value,
            Some(value) => self.carry(&value, types, adapt),
            None => self.read_failed = true,
        }
        self
    }

    /// `updateConstantForInput` in session — this constant, fresh from its port's definition, with
    /// what the port held before.
    pub(super) fn succeeding(
        mut self,
        before: &Self,
        types: &TypeHandles,
        adapt: &dyn Fn(&Value) -> Option<Value>,
    ) -> Self {
        if before.type_handle == self.type_handle {
            self.value = before.value.clone();
            self.read_failed = before.read_failed;
        } else if types.is_assignable(&before.type_handle, &self.type_handle) {
            self.carry(&before.value, types, adapt);
            self.read_failed = before.read_failed;
        } else if !before.read_failed {
            self.convert(&before.value, types, adapt);
        }
        self
    }

    /// A value of a type close enough: as it is, or else converted.
    fn carry(
        &mut self,
        value: &Value,
        types: &TypeHandles,
        adapt: &dyn Fn(&Value) -> Option<Value>,
    ) {
        if value.is_null() || !self.try_set(value, types) {
            self.convert(value, types, adapt);
        }
    }

    /// A value of another type: only as the graph converts it, even if it would fit. Otherwise the
    /// default stays.
    fn convert(
        &mut self,
        value: &Value,
        types: &TypeHandles,
        adapt: &dyn Fn(&Value) -> Option<Value>,
    ) {
        if let Some(adapted) = adapt(value) {
            self.try_set(&adapted, types);
        }
    }
}

fn saved_type(saved: &Value) -> Option<TypeHandle> {
    saved.get("type")?.as_str().map(TypeHandle::new)
}

/// Says in a saved constant that a codec made something else of its value. Java's has no need of it: there a
/// type without an accessor cannot be read at all.
const ENCODED: &str = "encoded";

fn is_encoded(saved: &Value) -> bool {
    saved.get(ENCODED) == Some(&Value::Bool(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAGGED: TypeHandle = TypeHandle::of("TAGGED");

    /// Saves as `{"own": value}` and takes nothing longer than five characters.
    fn own_codec() -> ValueCodec {
        ValueCodec::new(
            |value| Some(json!({ "own": value })),
            |saved| {
                let value = saved.get("own")?;
                (value.as_str()?.len() <= 5).then(|| value.clone())
            },
        )
    }

    fn types() -> TypeHandles {
        let mut types = TypeHandles::with_builtins();
        let tagged = TypeInfo::new(TypeDesc::Named("String"), "Tagged", json!(""));
        assert!(types.register(TAGGED, tagged));
        let vec3 = TypeInfo::new(TypeDesc::Named("Vec3"), "Vec3", json!([0.0, 0.0, 0.0]));
        assert!(types.register(TypeHandle::of("Vec3"), vec3));
        types
    }

    fn nothing(_: &Value) -> Option<Value> {
        None
    }

    #[test]
    fn a_type_holds_what_its_editor_takes() {
        let types = types();
        let hold = |handle: &TypeHandle, value| types.hold(handle, &value);
        assert_eq!(hold(&TypeHandle::INT, json!(3)), Some(json!(3)));
        assert_eq!(hold(&TypeHandle::INT, json!("3")), None);
        assert_eq!(hold(&TypeHandle::INT, json!(3_000_000_000_i64)), None);
        assert_eq!(hold(&TypeHandle::BOOL, json!(1)), None);
        assert_eq!(hold(&TypeHandle::STRING, json!("x")), Some(json!("x")));
        assert_eq!(hold(&TypeHandle::STRING, Value::Null), None);
        assert_eq!(hold(&TypeHandle::OBJECT, json!([1])), Some(json!([1])));
        assert_eq!(hold(&TypeHandle::OBJECT, Value::Null), Some(Value::Null));
        // A vector is checked too, though its editor by itself lets anything through.
        let vec3 = TypeHandle::of("Vec3");
        assert_eq!(
            hold(&vec3, json!([1.0, 2.0, 3.0])),
            Some(json!([1.0, 2.0, 3.0]))
        );
        assert_eq!(hold(&vec3, json!("up")), None);
        // Nobody can say what does not fit a type nobody knows.
        assert_eq!(
            hold(&TypeHandle::of("Later"), json!({"a": 1})),
            Some(json!({"a": 1}))
        );
    }

    #[test]
    fn types_go_into_each_other_as_declared() {
        let mut types = types();
        assert!(types.is_assignable(&TypeHandle::OBJECT, &TypeHandle::INT));
        assert!(!types.is_assignable(&TypeHandle::INT, &TypeHandle::OBJECT));
        assert!(!types.is_assignable(&TypeHandle::DOUBLE, &TypeHandle::FLOAT));
        // Both are an `i32`.
        assert!(types.is_assignable(&TypeHandle::COLOR, &TypeHandle::INT));
        assert!(!types.is_assignable(&TypeHandle::OBJECT, &TypeHandle::EXECUTION_FLOW));
        let (later, other) = (TypeHandle::of("Later"), TypeHandle::of("Other"));
        assert!(types.is_assignable(&later, &later) && !types.is_assignable(&later, &other));

        types.set_subtypes(|target, source| {
            (target, source) == (&TypeDesc::Named("Double"), &TypeDesc::Named("Float"))
        });
        assert!(types.is_assignable(&TypeHandle::DOUBLE, &TypeHandle::FLOAT));
        assert!(!types.is_assignable(&TypeHandle::FLOAT, &TypeHandle::DOUBLE));
        assert!(types.is_assignable(&TypeHandle::OBJECT, &TypeHandle::INT));
    }

    #[test]
    fn a_name_is_registered_once() {
        let mut types = types();
        let again = TypeInfo::new(TypeDesc::Named("Int"), "other", json!(1));
        assert!(!types.register(TypeHandle::INT, again.clone()));
        assert_eq!(types.default_value(&TypeHandle::INT), json!(0));
        assert!(
            !types.register(TypeHandle::EXECUTION_FLOW, again),
            "a sign has no values"
        );
        assert!(types.can_author_literal(&TypeHandle::INT));
        assert!(!types.can_author_literal(&TypeHandle::OBJECT));
    }

    #[test]
    fn a_constant_is_saved_with_its_type() {
        let types = types();
        let mut constant = Constant::new(TypeHandle::INT, &types).with_default(json!(4));
        assert!(constant.try_set(&json!(7), &types));
        assert!(!constant.try_set(&json!("seven"), &types));
        let saved = constant.save();
        assert_eq!(saved, json!({"type": "Int", "value": 7, "defaultValue": 4}));
        assert_eq!(Constant::load(&saved, &types), Some(constant.clone()));

        constant.serialized = false;
        assert_eq!(constant.save(), json!({ "type": "Int" }));
        assert!(Constant::load(&json!({ "value": 7 }), &types).is_none());

        let unreadable = json!({"type": "Int", "value": "seven", "defaultValue": 4});
        let failed = Constant::load(&unreadable, &types).unwrap();
        assert!(failed.read_failed);
        assert_eq!(failed.value, json!(0));
    }

    #[test]
    fn a_ports_codec_reads_before_its_type_does() {
        let types = types();
        let fresh = || Constant {
            codec: Some(own_codec()),
            ..Constant::new(TypeHandle::STRING, &types).with_default(json!("d"))
        };
        let restore = |value: Value| {
            let saved = json!({"type": "String", "value": value, "defaultValue": "stale"});
            fresh().restored(&saved, &types, &nothing)
        };
        assert_eq!(restore(json!({"own": "kept"})).value, json!("kept"));
        // Saved before the port had the codec.
        let old = restore(json!("abc"));
        assert_eq!((&old.value, old.read_failed), (&json!("abc"), false));
        assert_eq!(old.default, json!("d"), "the definition's, not the save's");
        assert_eq!(old.save()["value"], json!({"own": "abc"}));
        // One the codec would not take stands for one that could not be read.
        for lost in [json!("too long"), json!({"own": "too long"}), json!(5)] {
            let lost = restore(lost);
            assert_eq!((&lost.value, lost.read_failed), (&json!("d"), true));
        }
    }

    /// What there is without the codec: a type nobody can check, one with an editor, and one that is not there.
    #[test]
    fn what_a_lost_codec_wrote_is_no_value() {
        const LOOSE: TypeHandle = TypeHandle::of("Loose");
        let types_with = |codec| {
            let mut types = types();
            let loose = TypeInfo::new(TypeDesc::Named("Loose"), "Loose", json!("d"));
            assert!(types.register(LOOSE, TypeInfo { codec, ..loose }));
            types
        };
        let (with, without) = (types_with(Some(own_codec())), types_with(None));
        let mut constant = Constant::new(LOOSE, &with);
        constant.value = json!("kept");
        let saved = constant.save();
        assert_eq!(Constant::load(&saved, &with).unwrap().value, json!("kept"));
        let lost = Constant::load(&saved, &without).unwrap();
        assert_eq!((&lost.value, lost.read_failed), (&json!("d"), true));
        let port = Constant::new(LOOSE, &without).restored(&saved, &without, &nothing);
        assert_eq!((&port.value, port.read_failed), (&json!("d"), true));

        // It may be back the next time.
        let unknown = Constant::load(&saved, &types()).unwrap();
        assert!(!unknown.read_failed);
        let again = Constant::load(&unknown.save(), &with).unwrap();
        assert_eq!(again.value, json!("kept"));
        // A codec that changes nothing leaves nothing to lose.
        let plain = Constant::new(LOOSE, &without).with_default(json!("kept"));
        assert_eq!(plain.save().get(ENCODED), None);
        assert_eq!(Constant::load(&plain.save(), &without), Some(plain));
    }

    #[test]
    fn a_retyped_constant_keeps_what_the_graph_converts() {
        let types = types();
        let mut before = Constant::new(TypeHandle::STRING, &types);
        before.value = json!("kept");
        // One representation, another name.
        let tagged = || Constant::new(TAGGED, &types);
        assert_eq!(
            tagged().succeeding(&before, &types, &nothing).value,
            json!("kept")
        );

        let int = || Constant::new(TypeHandle::INT, &types).with_default(json!(1));
        let length = |value: &Value| Some(json!(value.as_str()?.len()));
        assert_eq!(int().succeeding(&before, &types, &length).value, json!(4));
        assert_eq!(int().succeeding(&before, &types, &nothing).value, json!(1));
        // Even a value the new type could hold is the graph's to convert.
        let any = Constant::new(TypeHandle::OBJECT, &types);
        assert_eq!(any.succeeding(&before, &types, &nothing).value, Value::Null);

        let saved = before.save();
        assert_eq!(
            tagged().restored(&saved, &types, &nothing).value,
            json!("kept")
        );
        let adapted = int().restored(&saved, &types, &length);
        assert_eq!((adapted.value, adapted.read_failed), (json!(4), false));
        let reset = int().restored(&saved, &types, &nothing);
        assert_eq!((reset.value, reset.read_failed), (json!(1), false));
    }

    #[test]
    fn a_value_that_is_not_saved_is_not_read() {
        let types = types();
        let mut fresh = Constant::new(TypeHandle::INT, &types).with_default(json!(2));
        fresh.serialized = false;
        let saved = json!({"type": "Int", "value": 9});
        assert_eq!(fresh.restored(&saved, &types, &nothing).value, json!(2));
    }
}
