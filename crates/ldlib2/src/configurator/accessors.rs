//! `configurator.accessors` — forty classes, one per type, that each build the editor for it.
//!
//! They differ in three things: the default value, the widget, and how a part is put back into the
//! whole. So there is one implementation, [`ValueAccessor`], made of the first two, and the third is
//! [`Binding::focus`]. The classes are the entries of [`builtins`], and only the collections, which
//! have to know their element's accessor, need a second implementation, [`CollectionAccessor`].
//!
//! # Where each class went
//!
//! | Java | [`TypeDesc`] | Value | Editor |
//! |---|---|---|---|
//! | `IConfiguratorAccessor` | | | the trait. `test` is the key it is registered under, and `DEFAULT` is finding none |
//! | `TypesAccessor` | | | [`ValueAccessor`]; its set of classes is one entry each |
//! | `NumberAccessor` | `Byte` `Short` `Int` `Integer` `Long` `Float` `Double` | a number | [`Editor::Number`], or [`Editor::Color`] |
//! | `BooleanAccessor` | `Bool` | a boolean | [`Editor::Toggle`] |
//! | `StringAccessor` | `String` | a string | [`Editor::Text`], or [`Editor::Selector`] |
//! | `StringArrayAccessor` | `Array(String)` | a list of strings | [`Editor::TextArea`] |
//! | `ComponentAccessor` | `Component` `Text` | its translation key | [`Editor::Text`] |
//! | `EnumAccessor` | `Enum`, and whatever [`enumeration`] is registered under | the constant's serde name | [`Editor::Selector`] |
//! | `Vector2f` `3f` `4f` `Accessor` | `Vec2` `Vec3` `Vec4` | glam's list | [`Editor::Row`]. A `Vec4` can be a colour |
//! | `Vector2d` `3d` `4d` `Accessor` | `DVec2` `DVec3` `DVec4` | glam's list | [`Editor::Row`] |
//! | `Vector2i` `3i` `4i` `Accessor` | `IVec2` `IVec3` `IVec4` | glam's list | [`Editor::Row`] |
//! | `BlockPosAccessor` | `BlockPos` | an `IVec3` | [`Editor::Row`] |
//! | `QuaternionAccessor` | `Quat` | glam's list | [`Editor::Row`] of three angles in degrees |
//! | `PivotAccessor` | `Pivot` | a `Vec2` | [`Editor::Row`] |
//! | `PositionAccessor` `SizeAccessor` | `Position` `Size` | [`Position`] [`Size`] | [`Editor::Row`] |
//! | `RangeAccessor` | `Range` | [`Range`] | [`Editor::Row`] |
//! | `AABBConfiguratorAccessor` | `Aabb` | `{"min": […], "max": […]}` | [`Editor::Row`] |
//! | `Translate2DAccessor` | `Translate2D` | `{"x": …, "y": …}` | [`Editor::Row`] of [`Editor::LengthPercent`] |
//! | `HDRColorAccessor` | `HDRColor` | [`HDRColor`] | [`Editor::HdrColor`] |
//! | `BlockAccessor` `ItemAccessor` `FluidAccessor` `EntityTypeAccessor` | `Block` `Item` `Fluid` `EntityType` | a registry id | [`Editor::Id`] |
//! | `ResourceLocationAccessor` | `ResourceLocation` `Identifier` | an id | [`Editor::Id`] |
//! | `BlockStateAccessor` | `BlockState` | [`BlockState`] | [`Editor::Slot`] |
//! | `ItemStackAccessor` | `ItemStack` | [`ItemStack`] | [`Editor::Slot`] |
//! | `FluidStackAccessor` | `FluidStack` | `{"id": …, "amount": …}` | [`Editor::Slot`] |
//! | `TagAccessor` | `Tag` `CompoundTag` `ListTag` | any value, an object, a list | [`Editor::Tag`] |
//! | `TransformRefAccessor` | `TransformRef` | the transform's id, or null | [`Editor::TransformRef`] |
//! | `IGuiTextureAccessor` | `IGuiTexture` | whatever the texture saves | [`Editor::Texture`] |
//! | `IRendererAccessor` | `IRenderer` | whatever the renderer saves | [`Editor::Renderer`] |
//! | `ArrayConfiguratorAccessor` `CollectionConfiguratorAccessor` | any `Array`, `List` or `Set` | a list | [`Editor::List`] |
//!
//! # What needs the game
//!
//! - Searching a registry, and what a [`Registry`] tag may be. The editor says which one to search.
//! - The JEI, REI and EMI ghost ingredients, and the inventory picker. Dropping a stack on a row is
//!   an [`edit`](ValueConfigurator::edit) with that stack.
//! - Which properties a block has, and their values. `BlockStateAccessor` offers a selector for each;
//!   here a property the state already carries gets a text row, and picking another block starts
//!   from none. A mod that can see the registry registers its own accessor over this one.
//! - A default written as text, `minecraft:oak_log[axis=x]`. A [`Configurable::default`] is the
//!   value itself, so there is no text to parse.
//!
//! # Deviations
//!
//! - `Vector4fAccessor` hands a `@ConfigColor` field's editor `ColorUtils::toVector4f` for a
//!   consumer. That computes the vector and drops it, so the colour cannot be edited. Here it can.
//! - `AABBConfiguratorAccessor` narrows its doubles to floats, and defaults each maximum to the
//!   minimum. Neither is kept: the one moves a box by up to a block, far from the origin.
//! - A stack whose count is set to zero keeps its id and its components, so that raising the count
//!   again brings it back. Java's turns into `ItemStack.EMPTY` and forgets them.
//! - A quaternion's angles default to the quaternion's `x`, `y` and `z` in Java, which are not
//!   angles. Here they default to the angles of the default.

use std::rc::Rc;

use glam::{DVec2, DVec3, DVec4, EulerRot, IVec2, IVec3, IVec4, Quat, Vec2, Vec3, Vec4};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, from_value, json, to_value};

use super::core::{
    Binding, ColorMode, ConfigSelector, Configurable, Configurator, ConfiguratorGroup,
    ConfiguratorKind, Editor, ListEditor, NumberEditor, NumberType, Registry, TagShape,
    ValueConfigurator,
};
use crate::math::{HDRColor, Position, Range, Size};
use crate::syncdata::TypeDesc;
use crate::utils::data::{BlockState, CompoundTag, ItemStack};
use crate::utils::shape::Aabb;
use crate::utils::text::Localization;
use crate::utils::{ColorUtils, Number};

/// `IConfiguratorAccessor<T>` — builds the editor for one type.
///
/// Java's `field` and `owner` arguments are there to read annotations from and invoke methods on.
/// Both are in the [`Configurable`] already. A value with no field behind it, such as a graph
/// variable, passes a default one.
pub trait IConfiguratorAccessor {
    /// `defaultValue` — what stands in for null, and what a list adds.
    fn default_value(&self, config: &Configurable) -> Value;

    /// `create` — a row called `name` that edits `binding`.
    fn create(&self, name: &str, binding: Binding, config: &Configurable) -> Configurator;
}

type DefaultFn = Box<dyn Fn(&Configurable) -> Value>;
type BuildFn = Box<dyn Fn(ValueConfigurator, &Configurable) -> ValueConfigurator>;

/// The one implementation behind every accessor that is not a collection's.
pub struct ValueAccessor {
    default: DefaultFn,
    build: BuildFn,
}

impl ValueAccessor {
    /// `default` has to look at [`Configurable::default`] itself. `build` is given the finished row
    /// with a plain text editor in it, and puts in the right one.
    pub fn new(
        default: impl Fn(&Configurable) -> Value + 'static,
        build: impl Fn(ValueConfigurator, &Configurable) -> ValueConfigurator + 'static,
    ) -> Self {
        Self {
            default: Box::new(default),
            build: Box::new(build),
        }
    }

    /// One widget that is the same for every field, and a default the field may override.
    pub fn widget(default: Value, editor: Editor) -> Self {
        Self::new(declared_or(default), move |row, _| ValueConfigurator {
            editor: editor.clone(),
            ..row
        })
    }
}

impl IConfiguratorAccessor for ValueAccessor {
    fn default_value(&self, config: &Configurable) -> Value {
        (self.default)(config)
    }

    fn create(&self, name: &str, binding: Binding, config: &Configurable) -> Configurator {
        let row = ValueConfigurator {
            editor: Editor::Text,
            binding,
            default: self.default_value(config),
            force_update: config.force_update,
            children: None,
        };
        Configurator::new(name, ConfiguratorKind::Value((self.build)(row, config)))
    }
}

/// `ArrayConfiguratorAccessor` and `CollectionConfiguratorAccessor`, which differ in what they copy
/// the elements out of and back into. Here both are a JSON list.
pub struct CollectionAccessor {
    /// `childAccessor`. `None` gives the elements bare rows.
    pub child: Option<Rc<dyn IConfiguratorAccessor>>,
    /// Whether it is a set, whose rows go by their element and not by their place.
    pub is_set: bool,
}

impl IConfiguratorAccessor for CollectionAccessor {
    /// Always empty: a declared default is the element's.
    fn default_value(&self, _: &Configurable) -> Value {
        json!([])
    }

    fn create(&self, name: &str, binding: Binding, config: &Configurable) -> Configurator {
        let list = config.list.clone().unwrap_or_default();
        let (element, element_config) = (self.child.clone(), config.clone());
        let add_default = list.add_default.unwrap_or_else(|| {
            Rc::new(move || match &element {
                Some(child) => child.default_value(&element_config),
                None => Value::Null,
            })
        });

        let is_set = self.is_set;
        let binding = if is_set { binding.sorted() } else { binding };
        let (child, custom) = (self.child.clone(), list.configurator);
        let (source, config_of_child) = (binding.clone(), config.clone());
        let children = move || {
            let elements = source.get().as_array().cloned().unwrap_or_default();
            elements
                .into_iter()
                .enumerate()
                .map(|(index, element)| {
                    let item = if is_set {
                        source.element(element)
                    } else {
                        source.item(index)
                    };
                    match (&custom, &child) {
                        (Some(custom), _) => custom(item),
                        (None, Some(child)) => child.create("", item, &config_of_child),
                        (None, None) => Configurator::new("", ConfiguratorKind::Blank),
                    }
                })
                .collect()
        };

        Configurator::new(
            name,
            ConfiguratorKind::Value(ValueConfigurator {
                editor: Editor::List(ListEditor {
                    collapse: config.collapse,
                    can_collapse: config.can_collapse,
                    can_add: list.can_add,
                    can_remove: list.can_remove,
                    can_reorder: list.can_reorder,
                    add_default,
                }),
                binding,
                default: json!([]),
                force_update: config.force_update,
                children: Some(Rc::new(children)),
            }),
        )
    }
}

/// `@LDLRegisterClient(registry = "ldlib2:configurator_accessor")` — every accessor Java registers.
pub fn builtins() -> Vec<(TypeDesc, Rc<dyn IConfiguratorAccessor>)> {
    let named: Vec<(&'static str, ValueAccessor)> = vec![
        ("Byte", number(NumberType::Byte)),
        ("Short", number(NumberType::Short)),
        ("Int", number(NumberType::Integer)),
        ("Integer", number(NumberType::Integer)),
        ("Long", number(NumberType::Long)),
        ("Float", number(NumberType::Float)),
        ("Double", number(NumberType::Double)),
        ("Bool", ValueAccessor::widget(json!(false), Editor::Toggle)),
        ("String", string()),
        ("Component", ValueAccessor::widget(json!(""), Editor::Text)),
        ("Text", ValueAccessor::widget(json!(""), Editor::Text)),
        ("Enum", enumeration::<Value>([])),
        // `Direction.getSerializedName`, in ordinal order.
        (
            "Direction",
            enumeration(["down", "up", "north", "south", "west", "east"]),
        ),
        ("Vec2", row(NumberType::Float, Vec2::ZERO, vec2_parts())),
        ("Vec3", row(NumberType::Float, Vec3::ZERO, vec3_parts())),
        ("Vec4", vec4()),
        ("DVec2", row(NumberType::Double, DVec2::ZERO, dvec2_parts())),
        ("DVec3", row(NumberType::Double, DVec3::ZERO, dvec3_parts())),
        ("DVec4", row(NumberType::Double, DVec4::ZERO, dvec4_parts())),
        (
            "IVec2",
            row(NumberType::Integer, IVec2::ZERO, ivec2_parts()),
        ),
        (
            "IVec3",
            row(NumberType::Integer, IVec3::ZERO, ivec3_parts()),
        ),
        (
            "IVec4",
            row(NumberType::Integer, IVec4::ZERO, ivec4_parts()),
        ),
        (
            "BlockPos",
            row(NumberType::Integer, IVec3::ZERO, ivec3_parts()),
        ),
        ("Quat", row(NumberType::Float, Quat::IDENTITY, quat_parts())),
        // `Pivot.CENTER`.
        (
            "Pivot",
            row(NumberType::Float, Vec2::splat(0.5), vec2_parts()),
        ),
        (
            "Position",
            row(NumberType::Integer, Position::ORIGIN, position_parts()),
        ),
        ("Size", row(NumberType::Integer, Size::ZERO, size_parts())),
        ("Range", range()),
        (
            "Aabb",
            row(NumberType::Double, Corners::UNIT, corner_parts()),
        ),
        ("Translate2D", translate_2d()),
        ("HDRColor", hdr_color()),
        ("Block", id("minecraft:air", Registry::Block)),
        ("Item", id("minecraft:air", Registry::Item)),
        ("Fluid", id("minecraft:water", Registry::Fluid)),
        ("EntityType", id("minecraft:pig", Registry::EntityType)),
        ("ResourceLocation", resource_location()),
        ("Identifier", resource_location()),
        ("BlockState", block_state()),
        ("ItemStack", item_stack()),
        ("FluidStack", fluid_stack()),
        (
            "Tag",
            ValueAccessor::widget(Value::Null, Editor::Tag(TagShape::Any)),
        ),
        (
            "CompoundTag",
            ValueAccessor::widget(json!({}), Editor::Tag(TagShape::Compound)),
        ),
        (
            "ListTag",
            ValueAccessor::widget(json!([]), Editor::Tag(TagShape::List)),
        ),
        (
            "TransformRef",
            ValueAccessor::widget(Value::Null, Editor::TransformRef),
        ),
        // Null is `IGuiTexture.EMPTY` and `IRenderer.EMPTY`.
        (
            "IGuiTexture",
            ValueAccessor::widget(Value::Null, Editor::Texture),
        ),
        (
            "IRenderer",
            ValueAccessor::widget(Value::Null, Editor::Renderer),
        ),
    ];

    let strings = TypeDesc::Array(Box::new(TypeDesc::Named("String")));
    let text_area = ValueAccessor::new(
        // Unlike other lists': `StringArrayAccessor` reads the annotation as the whole array.
        declared_or(json!([])),
        |row, _| ValueConfigurator {
            editor: Editor::TextArea,
            ..row
        },
    );
    named
        .into_iter()
        .map(|(name, accessor)| (TypeDesc::Named(name), accessor))
        .chain([(strings, text_area)])
        .map(|(desc, accessor)| (desc, Rc::new(accessor) as Rc<dyn IConfiguratorAccessor>))
        .collect()
}

/// The field's declared default, or else `fallback`.
fn declared_or(fallback: Value) -> impl Fn(&Configurable) -> Value {
    move |config| config.default.clone().unwrap_or_else(|| fallback.clone())
}

/// `NumberAccessor`. The default is the declared one, else the bottom of the range, else zero.
fn number(kind: NumberType) -> ValueAccessor {
    ValueAccessor::new(
        move |config| {
            let lowest = config.number.map_or(0.0, |number| number.min);
            let declared = config.default.as_ref().and_then(|value| kind.cast(value));
            declared
                .or_else(|| kind.cast(&json!(lowest)))
                .unwrap_or(json!(0))
        },
        move |row, config| ValueConfigurator {
            editor: match config.color {
                Some(ColorMode::Color) => Editor::Color,
                _ => Editor::Number(NumberEditor::new(kind, config.number.as_ref())),
            },
            ..row
        },
    )
}

/// `StringAccessor`.
fn string() -> ValueAccessor {
    ValueAccessor::new(declared_or(json!("")), |row, config| {
        match &config.selector {
            Some(selector) => select(row, selector.candidates.clone(), selector),
            None => row,
        }
    })
}

/// `EnumAccessor`, for an enum with these constants, to be registered under the enum's name.
///
/// `Class.getEnumConstants()` lists them in Java. Here whoever declares the enum does, or, for a
/// field described as plain `Enum`, the field's own [`ConfigSelector::candidates`]. A constant is
/// known by what serde writes for it, which is what `getEnumName` is after.
pub fn enumeration<T: Serialize>(constants: impl IntoIterator<Item = T>) -> ValueAccessor {
    let constants: Rc<[Value]> = constants
        .into_iter()
        .filter_map(|constant| to_value(constant).ok())
        .collect();
    let all = Rc::clone(&constants);
    let of_field = move |config: &Configurable| match &config.selector {
        Some(selector) if all.is_empty() => selector.candidates.clone(),
        _ => all.to_vec(),
    };

    ValueAccessor::new(
        // Any constant can be the default, not only a candidate.
        move |config| {
            let known = of_field(config);
            let declared = config.default.as_ref().filter(|v| known.contains(v));
            declared.or(known.first()).cloned().unwrap_or_default()
        },
        move |row, config| {
            let selector = config.selector.clone().unwrap_or_default();
            let narrowed = &selector.candidates;
            let offered = if constants.is_empty() {
                narrowed.clone()
            } else {
                constants
                    .iter()
                    .filter(|constant| narrowed.is_empty() || narrowed.contains(constant))
                    .cloned()
                    .collect()
            };
            select(row, offered, &selector)
        },
    )
}

/// `EnumAccessor.getEnumDisplayKey` — the translation key a selector shows for a constant:
/// `<enum>.<constant>` where there is a translation for that, or else the constant's own name.
///
/// Java looks under the constant's `name()`, `Direction.NORTH`, and falls back to its serialized
/// name, `north`. The name serde writes is the only one there is here, so it is used for both.
pub fn enum_display_key(translations: &Localization, enum_name: &str, constant: &Value) -> String {
    let Some(name) = constant.as_str() else {
        return constant.to_string();
    };
    let key = format!("{enum_name}.{name}");
    if translations.exists(&key) {
        key
    } else {
        name.to_string()
    }
}

/// `SelectorConfigurator`, or with a builder `ConfiguratorSelectorConfigurator`.
fn select(
    row: ValueConfigurator,
    candidates: Vec<Value>,
    config: &ConfigSelector,
) -> ValueConfigurator {
    let current = row.clone();
    let children = config.sub_configurator.clone().map(|build| {
        Rc::new(move || {
            let mut group = ConfiguratorGroup::default();
            build(&current.value(), &mut group);
            group.configurators
        }) as Rc<dyn Fn() -> Vec<Configurator>>
    });
    ValueConfigurator {
        editor: Editor::Selector {
            candidates,
            max_items: config.max,
        },
        children,
        ..row
    }
}

/// `whole` narrowed to one part of it, with that part's own default.
fn part<T>(
    whole: &ValueConfigurator,
    fallback: T,
    editor: Editor,
    get: impl Fn(&T) -> Value + 'static,
    set: impl Fn(T, &Value) -> Option<T> + 'static,
) -> ValueConfigurator
where
    T: Clone + Serialize + DeserializeOwned + 'static,
{
    let default = from_value(whole.default.clone()).unwrap_or(fallback);
    ValueConfigurator {
        editor,
        default: get(&default),
        binding: whole.binding.focus(default, get, set),
        force_update: whole.force_update,
        children: None,
    }
}

/// `whole` with a binding that takes nothing but a `T`. A field has a type to refuse the rest with,
/// but a value without a field behind it does not.
fn typed<T>(whole: &ValueConfigurator, fallback: T, editor: Editor) -> ValueConfigurator
where
    T: Clone + Serialize + DeserializeOwned + 'static,
{
    part(
        whole,
        fallback,
        editor,
        |value| to_value(value).unwrap_or(Value::Null),
        |_, value| from_value(value.clone()).ok(),
    )
}

/// One number of a [`row`].
struct Part<T> {
    name: &'static str,
    get: fn(&T) -> f64,
    set: fn(T, f64) -> T,
}

/// Parts that are plain fields of `$whole`.
macro_rules! parts {
    ($whole:ty as $number:ty: $($field:ident),+) => {
        vec![$(Part::<$whole> {
            name: stringify!($field),
            get: |whole| f64::from(whole.$field),
            set: |whole, number| {
                let mut next = whole;
                next.$field = number as $number;
                next
            },
        }),+]
    };
}

fn vec2_parts() -> Vec<Part<Vec2>> {
    parts!(Vec2 as f32: x, y)
}

fn vec3_parts() -> Vec<Part<Vec3>> {
    parts!(Vec3 as f32: x, y, z)
}

fn vec4_parts() -> Vec<Part<Vec4>> {
    parts!(Vec4 as f32: x, y, z, w)
}

fn dvec2_parts() -> Vec<Part<DVec2>> {
    parts!(DVec2 as f64: x, y)
}

fn dvec3_parts() -> Vec<Part<DVec3>> {
    parts!(DVec3 as f64: x, y, z)
}

fn dvec4_parts() -> Vec<Part<DVec4>> {
    parts!(DVec4 as f64: x, y, z, w)
}

fn ivec2_parts() -> Vec<Part<IVec2>> {
    parts!(IVec2 as i32: x, y)
}

fn ivec3_parts() -> Vec<Part<IVec3>> {
    parts!(IVec3 as i32: x, y, z)
}

fn ivec4_parts() -> Vec<Part<IVec4>> {
    parts!(IVec4 as i32: x, y, z, w)
}

fn position_parts() -> Vec<Part<Position>> {
    parts!(Position as i32: x, y)
}

fn size_parts() -> Vec<Part<Size>> {
    parts!(Size as i32: width, height)
}

/// `Quaternionf.getEulerAnglesXYZ`, in degrees.
fn degrees(rotation: &Quat) -> Vec3 {
    let (x, y, z) = rotation.to_euler(EulerRot::XYZ);
    Vec3::new(x.to_degrees(), y.to_degrees(), z.to_degrees())
}

/// `new Quaternionf().rotateXYZ(…)`, from degrees.
fn rotation(degrees: Vec3) -> Quat {
    Quat::from_euler(
        EulerRot::XYZ,
        degrees.x.to_radians(),
        degrees.y.to_radians(),
        degrees.z.to_radians(),
    )
}

fn quat_parts() -> Vec<Part<Quat>> {
    vec![
        Part {
            name: "x",
            get: |q| degrees(q).x.into(),
            set: |q, x| rotation(degrees(&q).with_x(x as f32)),
        },
        Part {
            name: "y",
            get: |q| degrees(q).y.into(),
            set: |q, y| rotation(degrees(&q).with_y(y as f32)),
        },
        Part {
            name: "z",
            get: |q| degrees(q).z.into(),
            set: |q, z| rotation(degrees(&q).with_z(z as f32)),
        },
    ]
}

/// An [`Aabb`] in the shape Java saves one, which `Aabb` itself has no serde for.
#[derive(Clone, Serialize, Deserialize)]
struct Corners {
    min: DVec3,
    max: DVec3,
}

impl Corners {
    const UNIT: Corners = Corners {
        min: DVec3::ZERO,
        max: DVec3::ONE,
    };

    /// `new AABB(…)`, which puts the corners in order.
    fn new(a: DVec3, b: DVec3) -> Self {
        let Aabb { min, max } = Aabb::new(a, b);
        Self { min, max }
    }
}

fn corner_parts() -> Vec<Part<Corners>> {
    vec![
        Part {
            name: "minX",
            get: |c| c.min.x,
            set: |c, x| Corners::new(c.min.with_x(x), c.max),
        },
        Part {
            name: "minY",
            get: |c| c.min.y,
            set: |c, y| Corners::new(c.min.with_y(y), c.max),
        },
        Part {
            name: "minZ",
            get: |c| c.min.z,
            set: |c, z| Corners::new(c.min.with_z(z), c.max),
        },
        Part {
            name: "maxX",
            get: |c| c.max.x,
            set: |c, x| Corners::new(c.min, c.max.with_x(x)),
        },
        Part {
            name: "maxY",
            get: |c| c.max.y,
            set: |c, y| Corners::new(c.min, c.max.with_y(y)),
        },
        Part {
            name: "maxZ",
            get: |c| c.max.z,
            set: |c, z| Corners::new(c.min, c.max.with_z(z)),
        },
    ]
}

/// Several numbers side by side: every vector accessor, and what is built like one.
///
/// With [`NumberType::Auto`] the type is the field's [`ConfigNumber::kind`](super::core::ConfigNumber),
/// or else a float.
fn row<T>(kind: NumberType, fallback: T, parts: Vec<Part<T>>) -> ValueAccessor
where
    T: Clone + Serialize + DeserializeOwned + 'static,
{
    let default = to_value(&fallback).unwrap_or(Value::Null);
    ValueAccessor::new(declared_or(default), move |whole, config| {
        let declared = config.number.map_or(NumberType::Auto, |number| number.kind);
        let kind = match (kind, declared) {
            (NumberType::Auto, NumberType::Auto) => NumberType::Float,
            (NumberType::Auto, declared) => declared,
            (own, _) => own,
        };
        let editor = NumberEditor::new(kind, config.number.as_ref());
        let rows: Vec<Configurator> = parts
            .iter()
            .map(|&Part { name, get, set }| {
                let number = part(
                    &whole,
                    fallback.clone(),
                    Editor::Number(editor),
                    move |whole| kind.cast(&json!(get(whole))).unwrap_or(Value::Null),
                    move |whole, number| Some(set(whole, number.as_f64()?)),
                );
                Configurator::new(name, ConfiguratorKind::Value(number))
            })
            .collect();
        ValueConfigurator {
            children: Some(Rc::new(move || rows.clone())),
            ..typed(&whole, fallback.clone(), Editor::Row)
        }
    })
}

/// `RangeAccessor`. The default is the declared range. Without one it is the declared default, which
/// Java does not look at, or else 0 to 1.
fn range() -> ValueAccessor {
    let unit = Range::of(Number::Float(0.0), Number::Float(1.0));
    let parts: Vec<Part<Range>> = vec![
        Part {
            name: "min",
            get: |range| range.min().as_f64(),
            set: |range, min| Range::of(Number::Float(min as f32), range.max()),
        },
        Part {
            name: "max",
            get: |range| range.max().as_f64(),
            set: |range, max| Range::of(range.min(), Number::Float(max as f32)),
        },
    ];
    ValueAccessor {
        default: Box::new(move |config| {
            let limits = config.number.map(|n| json!(Range::of_f64(n.min, n.max)));
            limits.unwrap_or_else(|| declared_or(json!(unit))(config))
        }),
        ..row(NumberType::Auto, unit, parts)
    }
}

/// `Vector4fAccessor`, which is also how a colour used to be stored.
fn vec4() -> ValueAccessor {
    let numbers = row(NumberType::Float, Vec4::ZERO, vec4_parts());
    ValueAccessor {
        build: Box::new(move |whole, config| match config.color {
            None => (numbers.build)(whole, config),
            Some(ColorMode::Color) => part(
                &whole,
                Vec4::ZERO,
                Editor::Color,
                |color| json!(ColorUtils::from_vec4(*color)),
                |_, argb| Some(ColorUtils::to_vec4(argb.as_i64()? as i32)),
            ),
            // `fromLegacyHDR` and `toLegacyHDR`: `w` is the intensity, and there is no alpha.
            Some(ColorMode::Hdr) => part(
                &whole,
                Vec4::ZERO,
                Editor::HdrColor { alpha: false },
                |old| json!(HDRColor::new(old.x, old.y, old.z, 1.0, old.w)),
                |_, color| {
                    let color: HDRColor = from_value(color.clone()).ok()?;
                    Some(Vec4::new(color.r, color.g, color.b, color.intensity))
                },
            ),
        }),
        default: declared_or_boxed(json!(Vec4::ZERO)),
    }
}

/// [`declared_or`], for building a [`ValueAccessor`] by its fields.
fn declared_or_boxed(fallback: Value) -> DefaultFn {
    Box::new(declared_or(fallback))
}

/// `HDRColorAccessor`. An emission offset starts out as no emission, a plain colour as white.
fn hdr_color() -> ValueAccessor {
    let is_offset = |config: &Configurable| config.color == Some(ColorMode::Hdr);
    ValueAccessor::new(
        move |config| {
            let plain = if is_offset(config) {
                HDRColor::black()
            } else {
                HDRColor::white()
            };
            declared_or(json!(plain))(config)
        },
        move |row, config| ValueConfigurator {
            editor: Editor::HdrColor {
                alpha: !is_offset(config),
            },
            ..row
        },
    )
}

/// `Translate2DAccessor`.
fn translate_2d() -> ValueAccessor {
    let zero = json!({"value": 0.0, "percent": false});
    let default = json!({"x": zero, "y": zero});
    ValueAccessor::new(declared_or(default), |whole, _| {
        let rows: Vec<Configurator> = ["x", "y"]
            .into_iter()
            .map(|axis| member(&whole, axis, axis, Editor::LengthPercent))
            .collect();
        let pasted = |_, value: &Value| {
            let length = |axis| Editor::LengthPercent.accept(value.get(axis)?);
            from_value(json!({"x": length("x")?, "y": length("y")?})).ok()
        };
        ValueConfigurator {
            children: Some(Rc::new(move || rows.clone())),
            ..part(
                &whole,
                CompoundTag::new(),
                Editor::Row,
                |lengths| json!(lengths),
                pasted,
            )
        }
    })
}

/// A row for one key of an object, called `name`.
fn member(
    whole: &ValueConfigurator,
    name: &str,
    key: &'static str,
    editor: Editor,
) -> Configurator {
    let value = part(
        whole,
        CompoundTag::new(),
        editor,
        move |object: &CompoundTag| object.get(key).cloned().unwrap_or(Value::Null),
        move |mut object, value| {
            object.insert(key.into(), value.clone());
            Some(object)
        },
    );
    Configurator::new(name, ConfiguratorKind::Value(value))
}

/// `BlockAccessor`, `ItemAccessor`, `FluidAccessor` and `EntityTypeAccessor`.
fn id(default: &str, registry: Registry) -> ValueAccessor {
    ValueAccessor::widget(json!(default), Editor::Id(Some(registry)))
}

/// `ResourceLocationAccessor`.
fn resource_location() -> ValueAccessor {
    ValueAccessor::new(declared_or(json!("ldlib2:default")), |row, config| {
        ValueConfigurator {
            editor: Editor::Id(config.registry),
            ..row
        }
    })
}

/// `ItemStackAccessor`. The default is `ItemStack.EMPTY`.
fn item_stack() -> ValueAccessor {
    stack(StackShape {
        registry: Registry::Item,
        default: json!(ItemStack::of("minecraft:air", 0)),
        id_label: "configurator.item",
        count: "count",
        count_label: "ldlib.gui.editor.configurator.count",
    })
}

/// `FluidStackAccessor`. The default is a bucket of water.
fn fluid_stack() -> ValueAccessor {
    stack(StackShape {
        registry: Registry::Fluid,
        default: json!({"id": "minecraft:water", "amount": 1000}),
        id_label: "configurator.fluid",
        count: "amount",
        count_label: "ldlib.gui.editor.configurator.amount",
    })
}

/// What an item stack and a fluid stack do not have in common.
struct StackShape {
    registry: Registry,
    default: Value,
    id_label: &'static str,
    /// The key the count is saved under.
    count: &'static str,
    count_label: &'static str,
}

/// An id, a count and components.
fn stack(shape: StackShape) -> ValueAccessor {
    let StackShape {
        registry,
        default,
        id_label,
        count,
        count_label,
    } = shape;
    ValueAccessor::new(declared_or(default), move |whole, _| {
        let id = part(
            &whole,
            CompoundTag::new(),
            Editor::Id(Some(registry)),
            |stack: &CompoundTag| stack.get("id").cloned().unwrap_or(Value::Null),
            // Picking something for an empty stack makes it a stack of one.
            move |mut stack, id| {
                let amount = stack.get(count).and_then(Value::as_i64).unwrap_or(0).max(1);
                stack.insert("id".into(), id.clone());
                stack.insert(count.into(), json!(amount));
                Some(stack)
            },
        );
        let amount = NumberEditor {
            min: 0.0,
            ..NumberEditor::new(NumberType::Integer, None)
        };
        let mut components = member(
            &whole,
            "components",
            "components",
            Editor::Tag(TagShape::Compound),
        );
        // A stack without any does not save the key.
        if let ConfiguratorKind::Value(value) = &mut components.kind {
            value.default = json!({});
        }
        let rows = vec![
            Configurator::new(id_label, ConfiguratorKind::Value(id)),
            member(&whole, count_label, count, Editor::Number(amount)),
            components,
        ];
        let pasted = |_, value: &Value| {
            let stack: CompoundTag = from_value(value.clone()).ok()?;
            stack.get("id")?.is_string().then_some(stack)
        };
        ValueConfigurator {
            children: Some(Rc::new(move || rows.clone())),
            ..part(
                &whole,
                CompoundTag::new(),
                Editor::Slot(registry),
                |stack| json!(stack),
                pasted,
            )
        }
    })
}

/// `BlockStateAccessor`. The default is air.
fn block_state() -> ValueAccessor {
    ValueAccessor::new(declared_or(json!(BlockState::default())), |whole, _| {
        let state = typed(&whole, BlockState::default(), Editor::Slot(Registry::Block));
        ValueConfigurator {
            children: Some(Rc::new(move || block_state_rows(&whole))),
            ..state
        }
    })
}

/// The block, and the properties of the state as it is now: `rebuildPropertyConfigurators`.
fn block_state_rows(whole: &ValueConfigurator) -> Vec<Configurator> {
    let block = part(
        whole,
        BlockState::default(),
        Editor::Id(Some(Registry::Block)),
        |state| json!(state.name),
        |_, block| Some(BlockState::of(block.as_str()?)),
    );
    let state: BlockState = from_value(whole.value()).unwrap_or_default();
    let property = |name: &String| {
        let (read, write) = (name.clone(), name.clone());
        let value = part(
            whole,
            BlockState::default(),
            Editor::Text,
            move |state: &BlockState| json!(state.properties.get(&read)),
            // Null once the block has changed under this row, as `hasProperty` guards against.
            move |mut state, value| {
                *state.properties.get_mut(&write)? = value.as_str()?.to_string();
                Some(state)
            },
        );
        Configurator::new(name.as_str(), ConfiguratorKind::Value(value))
    };
    let properties = ConfiguratorGroup {
        collapse: false,
        configurators: state.properties.keys().map(property).collect(),
        ..ConfiguratorGroup::default()
    };
    vec![
        Configurator::new("block", ConfiguratorKind::Value(block)),
        Configurator::new("properties", ConfiguratorKind::Group(properties)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::configurator::core::{ConfigList, ConfigNumber};
    use crate::configurator::parser::ConfiguratorAccessors;
    use std::cell::RefCell;
    use std::collections::HashSet;

    type Field = Rc<RefCell<Value>>;

    /// An editor for a loose value of type `desc`, which is what a graph variable gets.
    fn edit(desc: TypeDesc, value: Value, config: &Configurable) -> (Field, ValueConfigurator) {
        let field = Rc::new(RefCell::new(value));
        let (read, write) = (Rc::clone(&field), Rc::clone(&field));
        let binding = Binding::new(
            move || read.borrow().clone(),
            move |value| *write.borrow_mut() = value,
        );
        let accessor = ConfiguratorAccessors::with_builtins()
            .find_by_type(&desc)
            .expect("the type has an accessor");
        let row = accessor.create("row", binding, config);
        assert_eq!(row.name, "row");
        (field, row.as_value().expect("it edits a value").clone())
    }

    fn named(name: &'static str, value: Value) -> (Field, ValueConfigurator) {
        edit(TypeDesc::Named(name), value, &Configurable::default())
    }

    fn child(row: &ValueConfigurator, name: &str) -> ValueConfigurator {
        let children = row.children();
        let child = children.iter().find(|child| child.name == name);
        child.and_then(Configurator::as_value).unwrap().clone()
    }

    fn names(rows: &[Configurator]) -> Vec<&str> {
        rows.iter().map(|row| row.name.as_str()).collect()
    }

    #[test]
    fn every_builtin_shows_its_default_for_null_and_takes_it_back() {
        for (desc, accessor) in builtins() {
            let (field, row) = edit(desc.clone(), Value::Null, &Configurable::default());
            let default = accessor.default_value(&Configurable::default());
            assert_eq!(row.value(), default, "{desc:?}");
            row.edit(default.clone());
            assert_eq!(*field.borrow(), default, "{desc:?} refuses its own default");
        }
    }

    #[test]
    fn defaults_are_the_java_ones() {
        for (name, default) in [
            ("Int", json!(0)),
            ("Float", json!(0.0)),
            ("Bool", json!(false)),
            ("Direction", json!("down")),
            ("Quat", json!([0.0, 0.0, 0.0, 1.0])),
            ("Pivot", json!([0.5, 0.5])),
            ("Range", json!({"a": 0.0, "b": 1.0})),
            (
                "Aabb",
                json!({"min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 1.0]}),
            ),
            ("Fluid", json!("minecraft:water")),
            ("EntityType", json!("minecraft:pig")),
            ("ResourceLocation", json!("ldlib2:default")),
            (
                "FluidStack",
                json!({"id": "minecraft:water", "amount": 1000}),
            ),
        ] {
            assert_eq!(named(name, Value::Null).1.value(), default, "{name}");
        }
    }

    #[test]
    fn a_vector_is_edited_one_component_at_a_time() {
        let (field, row) = named("Vec3", json!([1.0, 2.0, 3.0]));
        assert!(matches!(row.editor, Editor::Row));
        assert_eq!(names(&row.children()), ["x", "y", "z"]);

        let y = child(&row, "y");
        assert_eq!(y.value(), json!(2.0));
        let action = y.edit(json!(5)).unwrap();
        assert_eq!(*field.borrow(), json!([1.0, 5.0, 3.0]));
        action.undo();
        assert_eq!(*field.borrow(), json!([1.0, 2.0, 3.0]));

        let (field, row) = named("BlockPos", json!([1, 2, 3]));
        child(&row, "z").edit(json!(-7.9));
        assert_eq!(*field.borrow(), json!([1, 2, -7]));

        let (field, row) = named("Size", json!({"width": 1, "height": 2}));
        assert_eq!(names(&row.children()), ["width", "height"]);
        child(&row, "height").edit(json!(9));
        assert_eq!(*field.borrow(), json!({"width": 1, "height": 9}));

        // What a double is for.
        let far = 29_999_999.5;
        let (field, row) = named("DVec3", json!([0.0, 0.0, 0.0]));
        child(&row, "x").edit(json!(far));
        assert_eq!(*field.borrow(), json!([far, 0.0, 0.0]));
    }

    #[test]
    fn a_range_of_numbers_holds_for_every_component() {
        let config = Configurable {
            number: Some(ConfigNumber {
                wheel: 0.5,
                ..ConfigNumber::range(0.0, 10.0)
            }),
            ..Configurable::default()
        };
        let (field, row) = edit(TypeDesc::Named("Vec2"), json!([1.0, 1.0]), &config);
        for row in row.children() {
            let number = row.as_value().unwrap();
            assert!(number.edit(json!(10.5)).is_none());
            assert!(matches!(&number.editor, Editor::Number(n) if n.wheel == 0.5));
        }
        assert_eq!(*field.borrow(), json!([1.0, 1.0]));
    }

    #[test]
    fn a_quaternion_is_edited_in_degrees() {
        let (field, row) = named("Quat", json!(Quat::IDENTITY));
        child(&row, "y").edit(json!(90.0));
        let turned: Quat = from_value(field.borrow().clone()).unwrap();
        assert!(turned.abs_diff_eq(Quat::from_rotation_y(90f32.to_radians()), 1e-6));

        let (field, row) = named("Quat", json!(rotation(Vec3::new(10.0, 20.0, 30.0))));
        let shown = child(&row, "x").value().as_f64().unwrap();
        assert!((shown - 10.0).abs() < 1e-4, "{shown}");
        child(&row, "z").edit(json!(-45.0));
        let turned: Quat = from_value(field.borrow().clone()).unwrap();
        assert!(turned.abs_diff_eq(rotation(Vec3::new(10.0, 20.0, -45.0)), 1e-6));
    }

    #[test]
    fn a_range_takes_its_default_and_its_type_from_the_declared_one() {
        let config = Configurable {
            number: Some(ConfigNumber {
                kind: NumberType::Integer,
                ..ConfigNumber::range(2.0, 8.0)
            }),
            ..Configurable::default()
        };
        let (field, row) = edit(TypeDesc::Named("Range"), Value::Null, &config);
        assert_eq!(row.value(), json!({"a": 2.0, "b": 8.0}));
        assert_eq!(child(&row, "min").value(), json!(2));

        child(&row, "max").edit(json!(5));
        let range: Range = from_value(field.borrow().clone()).unwrap();
        assert_eq!((range.min().as_f64(), range.max().as_f64()), (2.0, 5.0));
        assert!(child(&row, "max").edit(json!(9)).is_none());
    }

    #[test]
    fn a_box_keeps_its_corners_in_order() {
        let (field, row) = named("Aabb", Value::Null);
        assert_eq!(
            names(&row.children()),
            ["minX", "minY", "minZ", "maxX", "maxY", "maxZ"]
        );
        assert_eq!(child(&row, "maxY").value(), json!(1.0));
        child(&row, "minX").edit(json!(4.0));
        assert_eq!(
            *field.borrow(),
            json!({"min": [1.0, 0.0, 0.0], "max": [4.0, 1.0, 1.0]})
        );
    }

    #[test]
    fn numbers_default_to_the_bottom_of_their_range() {
        let ranged = Configurable {
            number: Some(ConfigNumber::range(2.5, 9.0)),
            ..Configurable::default()
        };
        let int = || TypeDesc::Named("Int");
        assert_eq!(edit(int(), Value::Null, &ranged).1.value(), json!(2));
        let declared = Configurable {
            default: Some(json!(7.0)),
            ..ranged
        };
        assert_eq!(edit(int(), Value::Null, &declared).1.value(), json!(7));
    }

    #[test]
    fn colours_can_hide_in_an_int_and_a_vector() {
        let config = |color| Configurable {
            color: Some(color),
            ..Configurable::default()
        };
        let (field, row) = edit(TypeDesc::Named("Int"), json!(-1), &config(ColorMode::Color));
        assert!(matches!(row.editor, Editor::Color));
        row.edit(json!(0x7F00_FF00));
        assert_eq!(*field.borrow(), json!(0x7F00_FF00));

        let vec4 = || TypeDesc::Named("Vec4");
        let (field, row) = edit(vec4(), json!(Vec4::ONE), &config(ColorMode::Color));
        assert_eq!(row.value(), json!(-1), "opaque white");
        let action = row.edit(json!(0xFF00_0000_u32 as i32)).unwrap();
        assert_eq!(*field.borrow(), json!([0.0, 0.0, 0.0, 1.0]));
        action.undo();
        assert_eq!(*field.borrow(), json!(Vec4::ONE));

        // The old encoding: `w` is the intensity, and it stays that on the way back.
        let (field, row) = edit(vec4(), json!([1.0, 0.5, 0.0, 3.0]), &config(ColorMode::Hdr));
        assert!(matches!(row.editor, Editor::HdrColor { alpha: false }));
        let color: HDRColor = from_value(row.value()).unwrap();
        assert_eq!(color, HDRColor::new(1.0, 0.5, 0.0, 1.0, 3.0));
        row.edit(json!(color.with_intensity(2.0)));
        assert_eq!(*field.borrow(), json!([1.0, 0.5, 0.0, 2.0]));

        assert!(matches!(
            edit(vec4(), json!(Vec4::ZERO), &Configurable::default())
                .1
                .editor,
            Editor::Row
        ));

        let hdr = || TypeDesc::Named("HDRColor");
        let (_, offset) = edit(hdr(), Value::Null, &config(ColorMode::Hdr));
        assert_eq!(offset.value(), json!(HDRColor::black()));
        let (_, plain) = named("HDRColor", Value::Null);
        assert_eq!(plain.value(), json!(HDRColor::white()));
        assert!(matches!(plain.editor, Editor::HdrColor { alpha: true }));
    }

    #[test]
    fn an_enum_offers_its_candidates_and_the_rows_of_its_choice() {
        let config = Configurable {
            default: Some(json!("up")),
            selector: Some(ConfigSelector {
                candidates: vec![json!("east"), json!("north"), json!("sideways")],
                sub_configurator: Some(Rc::new(|value, group| {
                    if value == "north" {
                        group.add(Configurator::new("NORTH", ConfiguratorKind::Blank));
                    }
                })),
                ..ConfigSelector::default()
            }),
            ..Configurable::default()
        };
        let direction = TypeDesc::Named("Direction");
        let (_, row) = edit(direction, Value::Null, &config);
        assert_eq!(
            row.value(),
            json!("up"),
            "a default need not be a candidate"
        );
        let Editor::Selector {
            candidates,
            max_items,
        } = &row.editor
        else {
            panic!("an enum is a selector");
        };
        assert_eq!(
            *candidates,
            [json!("north"), json!("east")],
            "in enum order"
        );
        assert_eq!(*max_items, 5);

        assert!(row.children().is_empty());
        assert!(row.edit(json!("west")).is_none(), "not offered");
        row.edit(json!("north")).unwrap();
        assert_eq!(names(&row.children()), ["NORTH"]);
    }

    #[test]
    fn a_plain_enum_goes_by_the_fields_candidates() {
        let config = Configurable {
            selector: Some(ConfigSelector {
                candidates: vec![json!("LINEAR"), json!("QUAD_IN")],
                ..ConfigSelector::default()
            }),
            ..Configurable::default()
        };
        let (field, row) = edit(TypeDesc::Named("Enum"), Value::Null, &config);
        assert_eq!(row.value(), json!("LINEAR"));
        row.edit(json!("QUAD_IN"));
        assert_eq!(*field.borrow(), json!("QUAD_IN"));

        // Nothing says what the constants are, so nothing can be picked.
        let (_, row) = named("Enum", json!("LINEAR"));
        assert!(row.edit(json!("QUAD_IN")).is_none());
        assert_eq!(row.value(), json!("LINEAR"));
    }

    #[test]
    fn an_enum_constant_is_translated_when_it_can_be() {
        let mut translations = Localization::default();
        translations.append([("Mode.FAST".to_string(), "Fast".to_string())]);
        let key = |constant| enum_display_key(&translations, "Mode", &constant);
        assert_eq!(key(json!("FAST")), "Mode.FAST");
        assert_eq!(key(json!("SLOW")), "SLOW");
        assert_eq!(key(Value::Null), "null");
    }

    #[test]
    fn a_list_edits_its_elements_with_their_own_accessor() {
        let config = Configurable {
            default: Some(json!(4)),
            number: Some(ConfigNumber::range(0.0, 10.0)),
            collapse: false,
            list: Some(ConfigList {
                can_remove: false,
                ..ConfigList::default()
            }),
            ..Configurable::default()
        };
        let ints = TypeDesc::List(Box::new(TypeDesc::Named("Int")));
        let (field, row) = edit(ints, json!([1, 2, 3]), &config);
        let Editor::List(list) = &row.editor else {
            panic!("a list is edited as one");
        };
        assert!(list.can_add && !list.can_remove && !list.collapse);
        assert_eq!(
            (list.add_default)(),
            json!(4),
            "the default is the element's"
        );

        let second = row.children()[1].as_value().unwrap().clone();
        assert!(
            second.edit(json!(11)).is_none(),
            "the range is the element's too"
        );
        let action = second.edit(json!(9)).unwrap();
        assert_eq!(*field.borrow(), json!([1, 9, 3]));

        // Adding and removing are edits of the list, and the rows follow.
        row.edit(json!([1, 9, 3, 4])).unwrap();
        assert_eq!(row.children().len(), 4);
        action.undo();
        assert_eq!(*field.borrow(), json!([1, 2, 3]));
        assert_eq!(row.children().len(), 3);
    }

    #[test]
    fn a_row_of_a_set_follows_its_element() {
        // A real `HashSet`, which comes back in another order each time.
        let set = Rc::new(RefCell::new(HashSet::from([1, 2, 3])));
        let (read, write) = (Rc::clone(&set), Rc::clone(&set));
        let binding = Binding::new(
            move || json!(*read.borrow()),
            move |value| {
                if let Ok(value) = from_value(value) {
                    *write.borrow_mut() = value;
                }
            },
        );
        let accessor = ConfiguratorAccessors::with_builtins()
            .find_by_type(&TypeDesc::Set(Box::new(TypeDesc::Named("Int"))))
            .unwrap();
        let row = accessor.create("row", binding, &Configurable::default());
        let row = row.as_value().unwrap();
        assert_eq!(row.value(), json!([1, 2, 3]));
        assert!(row.edit(json!([3, 1, 2])).is_none(), "the same set");

        // Typing 95 into the first row, one digit at a time.
        let first = row.children()[0].as_value().unwrap().clone();
        first.edit(json!(9)).unwrap();
        first.edit(json!(95)).unwrap();
        assert_eq!(*set.borrow(), HashSet::from([95, 2, 3]));
        assert_eq!(row.value(), json!([2, 3, 95]));
    }

    #[test]
    fn a_row_or_a_slot_takes_only_its_own_type() {
        // No field here to refuse them: this is what a graph variable is.
        for (name, wrong) in [
            ("Vec3", json!("abc")),
            ("Vec3", json!([1.0, 2.0])),
            ("Range", json!({"a": 1})),
            ("Translate2D", json!({"x": 1, "y": 2})),
            ("ItemStack", json!({"count": 3})),
            ("BlockState", json!("minecraft:stone")),
        ] {
            let (field, row) = named(name, Value::Null);
            assert!(row.edit(wrong).is_none(), "{name}");
            assert_eq!(*field.borrow(), Value::Null);
        }
        let list = TypeDesc::List(Box::new(TypeDesc::Named("Int")));
        let (_, row) = edit(list, json!([1]), &Configurable::default());
        assert!(row.edit(json!(1)).is_none());

        let (field, row) = named("Vec3", Value::Null);
        row.edit(json!([1, 2, 3])).unwrap();
        assert_eq!(
            *field.borrow(),
            json!([1.0, 2.0, 3.0]),
            "a whole one pasted"
        );
    }

    #[test]
    fn a_list_can_bring_its_own_rows_and_elements() {
        let config = Configurable {
            list: Some(ConfigList {
                configurator: Some(Rc::new(|item| {
                    Configurator::new(item.get().to_string(), ConfiguratorKind::Blank)
                })),
                add_default: Some(Rc::new(|| json!("fresh"))),
                ..ConfigList::default()
            }),
            ..Configurable::default()
        };
        // Nothing knows a `Widget`, which stops neither.
        let widgets = TypeDesc::Set(Box::new(TypeDesc::Named("Widget")));
        let (_, row) = edit(widgets.clone(), json!([1, 2]), &config);
        assert_eq!(names(&row.children()), ["1", "2"]);
        assert!(matches!(&row.editor, Editor::List(l) if (l.add_default)() == "fresh"));

        let (_, row) = edit(widgets, json!([1, 2]), &Configurable::default());
        assert_eq!(row.children().len(), 2);
        assert!(matches!(row.children()[0].kind, ConfiguratorKind::Blank));
    }

    #[test]
    fn string_arrays_are_text_but_string_lists_are_lists() {
        let string = || Box::new(TypeDesc::Named("String"));
        let config = Configurable {
            default: Some(json!(["a", "b"])),
            ..Configurable::default()
        };
        let (_, array) = edit(TypeDesc::Array(string()), Value::Null, &config);
        assert!(matches!(array.editor, Editor::TextArea));
        assert_eq!(array.value(), json!(["a", "b"]));

        let list = TypeDesc::List(string());
        let (_, list) = edit(list, json!(["a"]), &Configurable::default());
        assert!(matches!(list.editor, Editor::List(_)));
        assert!(matches!(
            list.children()[0].as_value().unwrap().editor,
            Editor::Text
        ));
    }

    #[test]
    fn a_stack_is_an_id_a_count_and_components() {
        let (field, row) = named("ItemStack", Value::Null);
        assert_eq!(
            names(&row.children()),
            [
                "configurator.item",
                "ldlib.gui.editor.configurator.count",
                "components"
            ]
        );
        child(&row, "configurator.item")
            .edit(json!("stone"))
            .unwrap();
        let read = || from_value::<ItemStack>(field.borrow().clone()).unwrap();
        assert_eq!(read(), ItemStack::of("minecraft:stone", 1));

        let count = child(&row, "ldlib.gui.editor.configurator.count");
        assert!(count.edit(json!(-1)).is_none());
        count.edit(json!(32)).unwrap();
        let components = child(&row, "components");
        assert_eq!(components.value(), json!({}));
        components.edit(json!({"minecraft:damage": 3})).unwrap();

        // The count and the components outlive the item.
        child(&row, "configurator.item")
            .edit(json!("minecraft:bow"))
            .unwrap();
        assert_eq!(read().count, 32);
        assert_eq!(read().components["minecraft:damage"], json!(3));

        let (field, row) = named("FluidStack", Value::Null);
        child(&row, "configurator.fluid").edit(json!("minecraft:lava"));
        assert_eq!(
            *field.borrow(),
            json!({"id": "minecraft:lava", "amount": 1000})
        );
    }

    #[test]
    fn a_block_state_offers_the_properties_it_has() {
        let mut furnace = BlockState::of("minecraft:furnace");
        furnace.properties.insert("lit".into(), "true".into());
        let (field, row) = named("BlockState", json!(furnace));
        let properties = |row: &ValueConfigurator| row.children()[1].as_group().unwrap().clone();

        let lit = properties(&row).configurators[0].clone();
        assert_eq!(lit.name, "lit");
        lit.as_value().unwrap().edit(json!("false")).unwrap();
        assert_eq!(field.borrow()["Properties"]["lit"], json!("false"));

        child(&row, "block").edit(json!("minecraft:stone")).unwrap();
        assert_eq!(*field.borrow(), json!(BlockState::of("minecraft:stone")));
        assert!(properties(&row).configurators.is_empty());
        // The row from before, still on screen somewhere.
        assert!(lit.as_value().unwrap().edit(json!("true")).is_none());
    }

    #[test]
    fn a_translation_has_a_length_for_each_axis() {
        let (field, row) = named("Translate2D", Value::Null);
        let half = json!({"value": 50.0, "percent": true});
        child(&row, "x").edit(half.clone()).unwrap();
        assert_eq!(
            *field.borrow(),
            json!({"x": half, "y": {"value": 0.0, "percent": false}})
        );
    }

    #[test]
    fn a_resource_location_can_say_where_it_points() {
        let config = Configurable {
            registry: Some(Registry::ItemTag),
            ..Configurable::default()
        };
        let location = || TypeDesc::Named("ResourceLocation");
        let (_, row) = edit(location(), Value::Null, &config);
        assert!(matches!(row.editor, Editor::Id(Some(Registry::ItemTag))));
        let (_, row) = named("ResourceLocation", Value::Null);
        assert!(matches!(row.editor, Editor::Id(None)));
        let (_, row) = named("Block", Value::Null);
        assert!(matches!(row.editor, Editor::Id(Some(Registry::Block))));
    }
}
