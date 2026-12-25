//! `gui.ui.style.values` — what the text right of the colon turns into.
//!
//! Java has a `StyleValue<T>` subclass per type, each a parser with a cached result. Here the results
//! are the variants of [`StyleValue`], and [`ValueKind`] says which of them a property holds and how
//! to read it. [`ValueKind::read`] is both halves of what Java splits between a `ValueParser` and a
//! `Codec`: a JSON string is LSS text, and anything else is the plain JSON form.
//!
//! # Where the twenty-three classes went
//!
//! | Java | Rust |
//! |---|---|
//! | `BoolValue`, `IntValue`, `ColorValue`, `FloatValue`, `DoubleValue`, `FloatOptionalValue` | a variant each |
//! | `StringValue`, `ComponentValue` | [`StyleValue::Text`]. A `ComponentValue` was `Component.translatable(raw)`, which without a `Component` is the raw key |
//! | `TooltipsValue` | [`StyleValue::Tooltips`], a list of such keys |
//! | `ResourceLocationValue` | [`StyleValue::Identifier`], checked and with its namespace filled in |
//! | `EnumValue<T>` | [`StyleValue::Keyword`]; [`StyleKeyword`] goes between it and a real enum |
//! | `DimensionValue`, `LPAValue` | [`StyleValue::Length`]. The two grammars are the same |
//! | `DimensionSizeValue`, `LPSizeValue` | [`StyleValue::LengthSize`], read with or without the keywords |
//! | `LPARectValue` | [`StyleValue::LengthRect`] |
//! | `GridValue`, `GridTemplateValue`, `GridAutoValue`, `GridTemplateAreasValue` | variants over taffy's own types |
//! | `Transform2DValue`, `TextureValue`, `TransitionValue` | [`Transform2D`], [`Texture`], [`Transition`] |
//!
//! # Where taffy fits and where it does not
//!
//! Grid placements, tracks, repetitions and areas are taffy's types. They count in 16 bits, so what is
//! past [`MAX_GRID_LINES`] is malformed here.
//!
//! Lengths are not. The Java fork of taffy lets a size be `min-content`, `max-content`, `fit-content`
//! or `stretch`, and taffy 0.9 only does that for grid tracks. [`Length`] keeps all of them, and its
//! `to_*` conversions are `None` for what the solver cannot be told.
//!
//! # Deviations
//!
//! - [`Transform2D`] is not [`math::Transform`](crate::math::Transform), which is a node in a 3D
//!   scene graph. This one is flat, has a pivot, and may move by a percentage of an element whose
//!   size is not known yet, so it becomes a [`Mat4`] only once it is.
//! - A percentage is kept as written, `50.0` for `50%`, so that it prints back unchanged.
//! - `TextureValue` built the texture. A [`Texture`] describes one, which
//!   [`gui::texture`](crate::gui::texture) draws, and `built-in(ui-mc:RECT)` stays the reference it is.
//!   An unknown function is therefore a reference too, where the Java, holding the list of providers,
//!   could tell it was a mistake.
//! - `border(…)` with the wrong arguments fell through a missing `break` into `sprite(…)`. It is
//!   malformed here. `rgb(…)` and `rgba(…)` work as a background, which their parentheses prevented.
//! - `repeat(2, 1fr 2fr)` works as CSS writes it, besides Java's `repeat(2, 1fr, 2fr)`, and may name
//!   lines. A bad track in it makes the template malformed instead of being left out. Commas between
//!   the tracks of any list do as well as spaces.
//! - What follows a texture reads its arguments as the `transform` property does. Java took a pair of
//!   numbers and nothing else there: `rotate(45deg)` was malformed, and `translate(5)` and `pivot(0, 0)`
//!   did nothing.
//! - The transition `opacity 0.3 QUAD_IN 0.1` keeps its ease. Java read one only without a delay. Its
//!   words may be more than one space apart.
//! - A number is finite, and nothing holds a NaN: see [`ValueKind::accepts`].
//! - Functions in functions go [`MAX_NESTING`] deep.
//!
//! Kept, though CSS differs: `grid-column: main` is one cell at the start of that area, and the whole
//! of it is `main / main`.

use std::fmt::{self, Display};

use glam::{Mat4, Vec2, Vec4};
use serde_json::{Value, json};
use taffy::style_helpers::{TaffyAuto, TaffyFitContent, TaffyMaxContent, TaffyMinContent, line};
use taffy::{
    AlignContent, AlignItems, CompactLength, Dimension, Display as LayoutDisplay, FlexDirection,
    FlexWrap, GridAutoFlow, GridPlacement, GridTemplateArea, GridTemplateComponent,
    GridTemplateRepetition, LengthPercentage, LengthPercentageAuto, Line, Point,
    Position as LayoutPosition, Rect as Edges, RepetitionCount, Size, TrackSizingFunction,
};

use super::animation::Transition;
use crate::math::Rect;
use crate::utils::ColorUtils;

/// The furthest grid line, the longest span and the most tracks LSS can ask for.
///
/// Taffy adds up what all the children of a grid ask for, in 16 bits, and panics on overflow in a debug
/// build. This cannot rule that out, but it then takes dozens of children and not one typo.
pub const MAX_GRID_LINES: u16 = 1_000;

/// How many parentheses deep a value may be. They are read by recursion, and a stack overflow is not an
/// error anyone can catch.
pub const MAX_NESTING: usize = 32;

/// `StyleValue<T>` once computed: every type a style property can hold.
#[derive(Clone, Debug, PartialEq)]
pub enum StyleValue {
    /// `BoolValue`.
    Bool(bool),
    /// `IntValue`.
    Int(i32),
    /// `ColorValue`, ARGB.
    Color(i32),
    /// `FloatValue`.
    Float(f32),
    /// `DoubleValue`.
    Double(f64),
    /// `FloatOptionalValue`. `None` is written `undefined`.
    OptionalFloat(Option<f32>),
    /// `StringValue` and `ComponentValue`.
    Text(String),
    /// `ResourceLocationValue`, always with its namespace.
    Identifier(String),
    /// `EnumValue`, spelled as in the table of its [`ValueKind::Keyword`].
    Keyword(&'static str),
    /// `TooltipsValue`, as translation keys.
    Tooltips(Vec<String>),
    /// `DimensionValue` and `LPAValue`.
    Length(Length),
    /// `DimensionSizeValue` and `LPSizeValue`.
    LengthSize(Size<Length>),
    /// `LPARectValue`.
    LengthRect(Edges<Length>),
    /// `GridValue`, one of `grid-row` and `grid-column`.
    GridLine(Line<GridPlacement>),
    /// `GridTemplateValue`.
    GridTemplate(GridTemplate),
    /// `GridAutoValue`.
    GridAuto(Vec<TrackSizingFunction>),
    /// `GridTemplateAreasValue`.
    GridAreas(Vec<GridTemplateArea<String>>),
    /// `Transform2DValue`.
    Transform(Transform2D),
    /// `TextureValue`.
    Texture(Texture),
    /// `TransitionValue`.
    Transition(Transition),
    /// A property of someone else's type, held as its [`ValueParser`](super::engine::ValueParser)
    /// left it.
    Custom(Value),
}

/// Which [`StyleValue`] a property holds — the `Class<T>`, `Codec<T>` and `ValueParser<T>` a Java
/// `Property` is built from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    /// [`StyleValue::Bool`].
    Bool,
    /// [`StyleValue::Int`].
    Int,
    /// [`StyleValue::Color`].
    Color,
    /// [`StyleValue::Float`].
    Float,
    /// [`StyleValue::Double`].
    Double,
    /// [`StyleValue::OptionalFloat`].
    OptionalFloat,
    /// [`StyleValue::Text`].
    Text,
    /// [`StyleValue::Identifier`].
    Identifier,
    /// [`StyleValue::Keyword`], one of these.
    Keyword(&'static [&'static str]),
    /// [`StyleValue::Tooltips`].
    Tooltips,
    /// [`StyleValue::Length`].
    Length,
    /// [`StyleValue::LengthSize`] of any lengths, `DimensionSizeValue`.
    LengthSize,
    /// [`StyleValue::LengthSize`] without the keywords, `LPSizeValue`.
    DefiniteSize,
    /// [`StyleValue::LengthRect`].
    LengthRect,
    /// [`StyleValue::GridLine`].
    GridLine,
    /// [`StyleValue::GridTemplate`].
    GridTemplate,
    /// [`StyleValue::GridAuto`].
    GridAuto,
    /// [`StyleValue::GridAreas`].
    GridAreas,
    /// [`StyleValue::Transform`].
    Transform,
    /// [`StyleValue::Texture`].
    Texture,
    /// [`StyleValue::Transition`].
    Transition,
    /// [`StyleValue::Custom`].
    Custom,
}

impl ValueKind {
    /// `StyleValue.compute` and `codec.parse` in one: LSS text from a JSON string, or a value as
    /// [`StyleValue::to_json`] writes it. `None` when it is malformed or some other type.
    pub fn read(self, value: &Value) -> Option<StyleValue> {
        let int = |value: &Value| value.as_i64().and_then(|n| i32::try_from(n).ok());
        let float = |value: &Value| value.as_f64().map(|n| n as f32).filter(|n| n.is_finite());
        match (self, value) {
            (Self::Custom, value) => Some(StyleValue::Custom(value.clone())),
            (kind, Value::String(text)) => kind.parse(text),
            (Self::Bool, Value::Bool(value)) => Some(StyleValue::Bool(*value)),
            (Self::Int, value) => int(value).map(StyleValue::Int),
            (Self::Color, value) => int(value).map(StyleValue::Color),
            (Self::Float, value) => float(value).map(StyleValue::Float),
            (Self::Double, value) => value.as_f64().map(StyleValue::Double),
            (Self::OptionalFloat, Value::Null) => Some(StyleValue::OptionalFloat(None)),
            (Self::OptionalFloat, value) => {
                float(value).map(|n| StyleValue::OptionalFloat(Some(n)))
            }
            (Self::Length, value) => float(value).map(|n| StyleValue::Length(Length::Px(n))),
            (Self::Tooltips, Value::Array(lines)) => {
                let lines = lines.iter().map(|line| line.as_str().map(str::to_owned));
                lines.collect::<Option<_>>().map(StyleValue::Tooltips)
            }
            _ => None,
        }
    }

    /// `StyleValue.doCompute` — LSS text.
    fn parse(self, text: &str) -> Option<StyleValue> {
        let text = text.trim();
        Some(match self {
            // `Boolean.parseBoolean`: whatever is not true is false.
            Self::Bool => StyleValue::Bool(text.eq_ignore_ascii_case("true")),
            Self::Int => StyleValue::Int(text.parse().ok()?),
            Self::Color => StyleValue::Color(color(text)?),
            Self::Float => StyleValue::Float(number(text)?),
            Self::Double => StyleValue::Double(text.parse().ok().filter(|n: &f64| n.is_finite())?),
            Self::OptionalFloat if text.eq_ignore_ascii_case("undefined") => {
                StyleValue::OptionalFloat(None)
            }
            Self::OptionalFloat => StyleValue::OptionalFloat(Some(number(text)?)),
            Self::Text => StyleValue::Text(text.to_owned()),
            Self::Identifier => StyleValue::Identifier(identifier(text)?),
            Self::Keyword(names) => StyleValue::Keyword(find_keyword(names, text)?),
            Self::Tooltips => StyleValue::Tooltips(vec![text.to_owned()]),
            Self::Length => StyleValue::Length(Length::parse(text)?),
            Self::LengthSize => {
                StyleValue::LengthSize(parse_size(text, Length::Auto, Length::parse)?)
            }
            Self::DefiniteSize => {
                StyleValue::LengthSize(parse_size(text, Length::ZERO, Length::parse_definite)?)
            }
            Self::LengthRect => StyleValue::LengthRect(parse_edges(text)?),
            Self::GridLine => StyleValue::GridLine(parse_grid_line(text)?),
            Self::GridTemplate => StyleValue::GridTemplate(GridTemplate::parse(text)?),
            // Java leaves out the tracks it cannot read.
            Self::GridAuto => {
                StyleValue::GridAuto(tokens(text).into_iter().filter_map(parse_track).collect())
            }
            Self::GridAreas => StyleValue::GridAreas(parse_areas(text)?),
            Self::Transform => StyleValue::Transform(Transform2D::parse(text)?),
            Self::Texture => StyleValue::Texture(Texture::parse(text)?),
            Self::Transition => StyleValue::Transition(Transition::parse(text)),
            Self::Custom => StyleValue::Custom(text.into()),
        })
    }

    /// Whether `value` is of this kind, which Java's generics settled.
    ///
    /// One with a NaN in it is of none. It does not equal itself, and would be news on every frame.
    pub fn accepts(self, value: &StyleValue) -> bool {
        let same = value;
        if value != same {
            return false;
        }
        match (self, value) {
            (Self::Keyword(names), StyleValue::Keyword(name)) => names.contains(name),
            (Self::DefiniteSize, StyleValue::LengthSize(size)) => {
                size.width.to_definite().is_some() && size.height.to_definite().is_some()
            }
            (kind, value) => matches!(
                (kind, value),
                (Self::Bool, StyleValue::Bool(_))
                    | (Self::Int, StyleValue::Int(_))
                    | (Self::Color, StyleValue::Color(_))
                    | (Self::Float, StyleValue::Float(_))
                    | (Self::Double, StyleValue::Double(_))
                    | (Self::OptionalFloat, StyleValue::OptionalFloat(_))
                    | (Self::Text, StyleValue::Text(_))
                    | (Self::Identifier, StyleValue::Identifier(_))
                    | (Self::Tooltips, StyleValue::Tooltips(_))
                    | (Self::Length, StyleValue::Length(_))
                    | (Self::LengthSize, StyleValue::LengthSize(_))
                    | (Self::LengthRect, StyleValue::LengthRect(_))
                    | (Self::GridLine, StyleValue::GridLine(_))
                    | (Self::GridTemplate, StyleValue::GridTemplate(_))
                    | (Self::GridAuto, StyleValue::GridAuto(_))
                    | (Self::GridAreas, StyleValue::GridAreas(_))
                    | (Self::Transform, StyleValue::Transform(_))
                    | (Self::Texture, StyleValue::Texture(_))
                    | (Self::Transition, StyleValue::Transition(_))
                    | (Self::Custom, StyleValue::Custom(_))
            ),
        }
    }

    /// `Property.allowTransition` as each property class sets it: the kinds with a way between two
    /// values that is not a jump.
    pub fn allows_transition(self) -> bool {
        matches!(
            self,
            Self::Int
                | Self::Color
                | Self::Float
                | Self::OptionalFloat
                | Self::Length
                | Self::LengthSize
                | Self::DefiniteSize
                | Self::LengthRect
                | Self::Transform
                | Self::Texture
        )
    }
}

impl StyleValue {
    /// The codec's other half, and the `XValue.toString` a configurator shows. Numbers, booleans and
    /// lists of tooltips are themselves, and everything else is its LSS text.
    pub fn to_json(&self) -> Value {
        match self {
            Self::Bool(value) => json!(value),
            Self::Int(value) | Self::Color(value) => json!(value),
            Self::Float(value) => json!(value),
            Self::Double(value) => json!(value),
            Self::OptionalFloat(value) => json!(value),
            Self::Text(value) | Self::Identifier(value) => json!(value),
            Self::Keyword(value) => json!(value),
            Self::Tooltips(value) => json!(value),
            Self::Length(value) => json!(value.to_string()),
            Self::LengthSize(size) if size.width == size.height => json!(size.width.to_string()),
            Self::LengthSize(size) => json!(format!("{} {}", size.width, size.height)),
            Self::LengthRect(edges) => json!(edges_text(edges)),
            Self::GridLine(line) => json!(grid_line_text(line)),
            Self::GridTemplate(value) => json!(value.to_string()),
            Self::GridAuto(tracks) => json!(join(tracks.iter().map(track_text))),
            Self::GridAreas(areas) => json!(areas_text(areas)),
            Self::Transform(value) => json!(value.to_string()),
            Self::Texture(value) => json!(value.to_string()),
            Self::Transition(value) => json!(value.to_string()),
            Self::Custom(value) => value.clone(),
        }
    }

    /// `Property.getInterpolator().interpolate` — the value `t` of the way to `to`, exact at both
    /// ends. What cannot be mixed, `IValueInterpolator.BINARY`, changes over half way.
    ///
    /// The other two constants of `IValueInterpolator`, `SNAP_TO_END` and `NEVER_INTERPOLATE`, were
    /// never used by a property.
    pub fn interpolate(&self, to: &Self, t: f32) -> Self {
        if t == 0.0 {
            return self.clone();
        }
        if t == 1.0 {
            return to.clone();
        }
        match (self, to) {
            (Self::Int(a), Self::Int(b)) => {
                let (a, b) = (f64::from(*a), f64::from(*b));
                // `Math.round` takes a half up, not away from zero.
                Self::Int((a + (b - a) * f64::from(t) + 0.5).floor() as i32)
            }
            (Self::Color(a), Self::Color(b)) => {
                Self::Color(ColorUtils::blend_oklab_color(*a, *b, t))
            }
            (Self::Float(a), Self::Float(b)) => Self::Float(lerp(*a, *b, t)),
            (Self::OptionalFloat(Some(a)), Self::OptionalFloat(Some(b))) => {
                Self::OptionalFloat(Some(lerp(*a, *b, t)))
            }
            (Self::Length(a), Self::Length(b)) => Self::Length(a.lerp(*b, t)),
            (Self::LengthSize(a), Self::LengthSize(b)) => Self::LengthSize(Size {
                width: a.width.lerp(b.width, t),
                height: a.height.lerp(b.height, t),
            }),
            (Self::LengthRect(a), Self::LengthRect(b)) => Self::LengthRect(Edges {
                left: a.left.lerp(b.left, t),
                right: a.right.lerp(b.right, t),
                top: a.top.lerp(b.top, t),
                bottom: a.bottom.lerp(b.bottom, t),
            }),
            (Self::Transform(a), Self::Transform(b)) => Self::Transform(a.lerp(b, t)),
            (Self::Texture(a), Self::Texture(b)) => Self::Texture(a.interpolate(b, t)),
            _ => if t < 0.5 { self } else { to }.clone(),
        }
    }
}

macro_rules! style_value_from {
    ($($ty:ty => $variant:ident),* $(,)?) => {
        $(impl From<$ty> for StyleValue {
            fn from(value: $ty) -> Self {
                Self::$variant(value)
            }
        })*
    };
}

style_value_from! {
    bool => Bool,
    i32 => Int,
    f32 => Float,
    f64 => Double,
    Option<f32> => OptionalFloat,
    String => Text,
    Length => Length,
    Size<Length> => LengthSize,
    Edges<Length> => LengthRect,
    Line<GridPlacement> => GridLine,
    GridTemplate => GridTemplate,
    Vec<TrackSizingFunction> => GridAuto,
    Vec<GridTemplateArea<String>> => GridAreas,
    Transform2D => Transform,
    Texture => Texture,
    Transition => Transition,
}

impl<T: StyleKeyword> From<T> for StyleValue {
    fn from(value: T) -> Self {
        Self::Keyword(value.keyword())
    }
}

// ---- scalars ----

/// `Float.parseFloat`, its optional type suffix included.
pub(super) fn number(text: &str) -> Option<f32> {
    let text = text.trim();
    let digits = text.strip_suffix(['f', 'F', 'd', 'D']).unwrap_or(text);
    digits.parse().ok().filter(|n: &f32| n.is_finite())
}

/// [`ColorUtils::parse_color`], which slices by byte and so must not see anything but ASCII.
fn color(text: &str) -> Option<i32> {
    text.is_ascii().then(|| ColorUtils::parse_color(text))?
}

/// `ResourceLocation.tryParse(text).toString()`.
pub(crate) fn identifier(text: &str) -> Option<String> {
    let (namespace, path) = match text.split_once(':') {
        None | Some(("", _)) => ("minecraft", text.trim_start_matches(':')),
        Some(parts) => parts,
    };
    let is_name = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-.".contains(c);
    let is_valid = namespace.chars().all(is_name)
        && !path.is_empty()
        && path.chars().all(|c| c == '/' || is_name(c));
    is_valid.then(|| format!("{namespace}:{path}"))
}

fn is_too_deep(text: &str) -> bool {
    let mut depth = 0_usize;
    text.bytes().any(|byte| {
        match byte {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth > MAX_NESTING
    })
}

fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

fn join(parts: impl Iterator<Item = String>) -> String {
    parts.collect::<Vec<_>>().join(" ")
}

// ---- keywords ----

/// An enum LSS can name — what `EnumValue` got from `Class.getEnumConstants()`.
pub trait StyleKeyword: Copy + PartialEq + 'static {
    /// The names, `FLEX_START` spelled `flex-start`.
    const NAMES: &'static [&'static str];
    /// The constants, in the order of [`Self::NAMES`].
    const VALUES: &'static [Self];

    /// The name of this constant.
    fn keyword(self) -> &'static str {
        let at = Self::VALUES.iter().position(|value| *value == self);
        at.map_or("", |at| Self::NAMES[at])
    }

    /// `EnumValue.find`.
    fn from_keyword(text: &str) -> Option<Self> {
        let name = find_keyword(Self::NAMES, text)?;
        let at = Self::NAMES.iter().position(|other| *other == name)?;
        Some(Self::VALUES[at])
    }
}

/// `EnumValue.find` — by name, whatever its case and whether its words are joined by `-`, `_`, a
/// space or nothing.
fn find_keyword(names: &'static [&'static str], text: &str) -> Option<&'static str> {
    let normalize = |name: &str| -> String {
        let letters = name
            .chars()
            .filter(|c| !matches!(c, '-' | '_') && !c.is_whitespace());
        letters.flat_map(char::to_lowercase).collect()
    };
    let wanted = normalize(text);
    names.iter().copied().find(|name| normalize(name) == wanted)
}

macro_rules! keywords {
    ($($ty:ty { $($name:literal => $value:expr),* $(,)? })*) => {
        $(impl StyleKeyword for $ty {
            const NAMES: &'static [&'static str] = &[$($name),*];
            const VALUES: &'static [Self] = &[$($value),*];
        })*
    };
}

/// `dev.vfyjxf.taffy.style.TaffyDirection`, which taffy 0.9 has no counterpart to. The property can
/// be set and read, and the solver lays everything out left to right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutDirection {
    /// `INHERIT`.
    #[default]
    Inherit,
    /// `LTR`.
    LeftToRight,
    /// `RTL`.
    RightToLeft,
}

/// `SpriteTexture.WrapMode` — what a sprite does past its edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WrapMode {
    /// `CLAMP`.
    #[default]
    Clamp,
    /// `REPEAT`.
    Repeat,
    /// `MIRRORED_REPEAT`.
    MirroredRepeat,
}

keywords! {
    LayoutDisplay {
        "block" => Self::Block, "flex" => Self::Flex, "grid" => Self::Grid, "none" => Self::None,
    }
    LayoutDirection {
        "inherit" => Self::Inherit, "ltr" => Self::LeftToRight, "rtl" => Self::RightToLeft,
    }
    FlexDirection {
        "row" => Self::Row, "column" => Self::Column,
        "row-reverse" => Self::RowReverse, "column-reverse" => Self::ColumnReverse,
    }
    FlexWrap {
        "no-wrap" => Self::NoWrap, "wrap" => Self::Wrap, "wrap-reverse" => Self::WrapReverse,
    }
    LayoutPosition { "relative" => Self::Relative, "absolute" => Self::Absolute }
    GridAutoFlow {
        "row" => Self::Row, "column" => Self::Column,
        "row-dense" => Self::RowDense, "column-dense" => Self::ColumnDense,
    }
    // Java's `AUTO` constant is taffy's `None`.
    Option<AlignItems> {
        "auto" => None, "start" => Some(AlignItems::Start), "end" => Some(AlignItems::End),
        "flex-start" => Some(AlignItems::FlexStart), "flex-end" => Some(AlignItems::FlexEnd),
        "center" => Some(AlignItems::Center), "stretch" => Some(AlignItems::Stretch),
        "baseline" => Some(AlignItems::Baseline),
    }
    Option<AlignContent> {
        "auto" => None, "start" => Some(AlignContent::Start), "end" => Some(AlignContent::End),
        "flex-start" => Some(AlignContent::FlexStart), "flex-end" => Some(AlignContent::FlexEnd),
        "center" => Some(AlignContent::Center), "stretch" => Some(AlignContent::Stretch),
        "space-between" => Some(AlignContent::SpaceBetween),
        "space-evenly" => Some(AlignContent::SpaceEvenly),
        "space-around" => Some(AlignContent::SpaceAround),
    }
    WrapMode {
        "clamp" => Self::Clamp, "repeat" => Self::Repeat, "mirrored-repeat" => Self::MirroredRepeat,
    }
}

// ---- lengths ----

/// `TaffyDimension`, `LengthPercentageAuto`, `LengthPercentage` and `LengthPercent`, which differ
/// only in which of these they allow.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Length {
    /// `auto`.
    #[default]
    Auto,
    /// `10px`, or just `10`.
    Px(f32),
    /// `50%`, as `50.0`.
    Percent(f32),
    /// `min-content`.
    MinContent,
    /// `max-content`.
    MaxContent,
    /// `fit-content`.
    FitContent,
    /// `stretch`.
    Stretch,
}

impl Length {
    /// `LengthPercentage.ZERO` and its likes.
    pub const ZERO: Self = Self::Px(0.0);

    /// `DimensionValue.parse` and `LPAValue.parse`. Nothing at all is `auto`.
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Self::Auto,
            "min-content" => Self::MinContent,
            "max-content" => Self::MaxContent,
            "fit-content" => Self::FitContent,
            "stretch" => Self::Stretch,
            other => return Self::parse_definite(other),
        })
    }

    /// `LPSizeValue.parseLengthPercentage` — an amount, not a keyword.
    pub fn parse_definite(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        if let Some(percent) = text.strip_suffix('%') {
            return number(percent).map(Self::Percent);
        }
        number(text.strip_suffix("px").unwrap_or(&text)).map(Self::Px)
    }

    /// `LengthPercent.resolve` — the pixels this is of `whole`, or `None` for a keyword.
    pub fn resolve(self, whole: f32) -> Option<f32> {
        match self {
            Self::Px(px) => Some(px),
            Self::Percent(percent) => Some(percent / 100.0 * whole),
            _ => None,
        }
    }

    /// The interpolator `DimensionProperty`, `LPAProperty` and their composites repeat. Only two
    /// amounts in the same unit mix.
    pub fn lerp(self, to: Self, t: f32) -> Self {
        match (self, to) {
            (Self::Px(a), Self::Px(b)) => Self::Px(lerp(a, b, t)),
            (Self::Percent(a), Self::Percent(b)) => Self::Percent(lerp(a, b, t)),
            _ if t < 0.5 => self,
            _ => to,
        }
    }

    /// For padding, borders and gaps, which taffy wants an amount for. `None` for every keyword.
    pub fn to_definite(self) -> Option<LengthPercentage> {
        match self {
            Self::Px(px) => Some(LengthPercentage::length(px)),
            Self::Percent(percent) => Some(LengthPercentage::percent(percent / 100.0)),
            _ => None,
        }
    }

    /// For margins and insets. `None` for the keywords about content.
    pub fn to_inset(self) -> Option<LengthPercentageAuto> {
        match self {
            Self::Auto => Some(LengthPercentageAuto::auto()),
            other => other.to_definite().map(Into::into),
        }
    }

    /// For sizes. `None` for the keywords about content, which taffy 0.9 only takes for grid tracks.
    pub fn to_dimension(self) -> Option<Dimension> {
        self.to_inset().map(Into::into)
    }
}

impl From<f32> for Length {
    fn from(px: f32) -> Self {
        Self::Px(px)
    }
}

impl Display for Length {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Px(px) => write!(f, "{px}px"),
            Self::Percent(percent) => write!(f, "{percent}%"),
            Self::MinContent => f.write_str("min-content"),
            Self::MaxContent => f.write_str("max-content"),
            Self::FitContent => f.write_str("fit-content"),
            Self::Stretch => f.write_str("stretch"),
        }
    }
}

/// `DimensionSizeValue.parse` and `LPSizeValue.parse` — width and height, or one for both.
fn parse_size(
    text: &str,
    empty: Length,
    parse: impl Fn(&str) -> Option<Length>,
) -> Option<Size<Length>> {
    let mut parts = text.split_whitespace();
    let width = parts.next().map_or(Some(empty), &parse)?;
    let height = parts.next().map_or(Some(width), &parse)?;
    Some(Size { width, height })
}

/// `LPARectValue.parse` — one to four sides, clockwise from the top as in CSS.
fn parse_edges(text: &str) -> Option<Edges<Length>> {
    let sides: Vec<_> = text
        .split_whitespace()
        .map(Length::parse)
        .collect::<Option<_>>()?;
    let (top, right, bottom, left) = match sides[..] {
        [] => (Length::Auto, Length::Auto, Length::Auto, Length::Auto),
        [all] => (all, all, all, all),
        [vertical, horizontal] => (vertical, horizontal, vertical, horizontal),
        [top, horizontal, bottom] => (top, horizontal, bottom, horizontal),
        [top, right, bottom, left] => (top, right, bottom, left),
        _ => return None,
    };
    Some(Edges {
        left,
        right,
        top,
        bottom,
    })
}

/// `LPARectValue.toString` — with as few sides as say it.
fn edges_text(edges: &Edges<Length>) -> String {
    let Edges {
        left,
        right,
        top,
        bottom,
    } = edges;
    if left != right {
        format!("{top} {right} {bottom} {left}")
    } else if top != bottom {
        format!("{top} {left} {bottom}")
    } else if top != left {
        format!("{top} {left}")
    } else {
        top.to_string()
    }
}

// ---- grid ----

/// `data.GridTemplate` — the tracks of `grid-template-rows` or `grid-template-columns`.
///
/// Java's third list, `simples`, is the same tracks without the repeats, for a solver that did not
/// know them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GridTemplate {
    /// `repeats`.
    pub components: Vec<GridTemplateComponent<String>>,
    /// `names`, by line: one entry more than there are components, or none when no line has a name.
    pub line_names: Vec<Vec<String>>,
}

impl GridTemplate {
    /// `GridTemplateValue.parse`.
    pub fn parse(text: &str) -> Option<Self> {
        let (components, line_names) = parse_tracks(text, |token| {
            match token
                .strip_prefix("repeat(")
                .and_then(|args| args.strip_suffix(')'))
            {
                Some(args) => parse_repeat(args).map(GridTemplateComponent::Repeat),
                None => parse_track(token).map(GridTemplateComponent::Single),
            }
        })?;
        let tracks = components.iter().map(|component| match component {
            GridTemplateComponent::Single(_) => 1,
            GridTemplateComponent::Repeat(repeat) => match repeat.count {
                RepetitionCount::Count(count) => usize::from(count) * repeat.tracks.len(),
                _ => repeat.tracks.len(),
            },
        });
        // Without names of its own taffy does not look for those in a repeat either.
        let is_named = line_names.iter().any(|names| !names.is_empty())
            || components.iter().any(|component| match component {
                GridTemplateComponent::Single(_) => false,
                GridTemplateComponent::Repeat(repeat) => {
                    repeat.line_names.iter().any(|names| !names.is_empty())
                }
            });
        (tracks.sum::<usize>() <= usize::from(MAX_GRID_LINES)).then(|| Self {
            components,
            line_names: if is_named { line_names } else { Vec::new() },
        })
    }
}

impl Display for GridTemplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let components = self.components.iter().map(|component| match component {
            GridTemplateComponent::Single(track) => track_text(track),
            GridTemplateComponent::Repeat(repeat) => {
                let count = match repeat.count {
                    RepetitionCount::AutoFill => "auto-fill".to_owned(),
                    RepetitionCount::AutoFit => "auto-fit".to_owned(),
                    RepetitionCount::Count(count) => count.to_string(),
                };
                let tracks = repeat.tracks.iter().map(track_text);
                format!(
                    "repeat({count}, {})",
                    tracks_text(tracks, &repeat.line_names)
                )
            }
        });
        f.write_str(&tracks_text(components, &self.line_names))
    }
}

/// Items with the names of the lines around them, `[start] 1fr [end]`.
fn tracks_text(items: impl Iterator<Item = String>, line_names: &[Vec<String>]) -> String {
    let mut names = line_names.iter().map(|names| match names[..] {
        [] => String::new(),
        _ => format!("[{}]", names.join(" ")),
    });
    let mut parts = vec![names.next().unwrap_or_default()];
    for item in items {
        parts.push(item);
        parts.push(names.next().unwrap_or_default());
    }
    join(parts.into_iter().filter(|part| !part.is_empty()))
}

/// `GridTemplateValue.tokenize` — splits at spaces and commas outside parentheses and brackets.
fn tokens(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let (mut start, mut depth, mut is_in_names) = (0, 0, false);
    for (at, c) in text.char_indices() {
        let (end, next) = match c {
            '(' => {
                depth += 1;
                continue;
            }
            ')' => {
                depth -= 1;
                continue;
            }
            '[' if depth == 0 => {
                is_in_names = true;
                (at, at)
            }
            ']' if depth == 0 => {
                is_in_names = false;
                (at + 1, at + 1)
            }
            c if (c == ',' || c.is_whitespace()) && depth == 0 && !is_in_names => {
                (at, at + c.len_utf8())
            }
            _ => continue,
        };
        found.push(&text[start..end]);
        start = next;
    }
    found.push(&text[start..]);
    let found = found.into_iter().map(str::trim);
    found.filter(|token| !token.is_empty()).collect()
}

/// The items of a track list, and the names of the lines before, between and after them.
fn parse_tracks<T>(
    text: &str,
    item: impl Fn(&str) -> Option<T>,
) -> Option<(Vec<T>, Vec<Vec<String>>)> {
    let (mut items, mut line_names) = (Vec::new(), vec![Vec::new()]);
    for token in tokens(text) {
        let names = token
            .strip_prefix('[')
            .and_then(|names| names.strip_suffix(']'));
        match names {
            Some(names) if names.trim().is_empty() => return None,
            Some(names) => {
                let names = names.split_whitespace().map(str::to_owned);
                line_names.last_mut()?.extend(names);
            }
            None => {
                items.push(item(token)?);
                line_names.push(Vec::new());
            }
        }
    }
    Some((items, line_names))
}

/// `GridTemplateValue.parseRepeat`.
fn parse_repeat(args: &str) -> Option<GridTemplateRepetition<String>> {
    let (count, tracks) = args.split_once(',')?;
    let count = match count.trim() {
        "auto-fill" => RepetitionCount::AutoFill,
        "auto-fit" => RepetitionCount::AutoFit,
        count => RepetitionCount::Count(count.parse().ok().filter(|count| *count > 0)?),
    };
    // All the line names, empty ones too: taffy counts lines by them and underflows without.
    let (tracks, line_names) = parse_tracks(tracks, parse_track)?;
    (!tracks.is_empty()).then_some(GridTemplateRepetition {
        count,
        tracks,
        line_names,
    })
}

/// `GridTemplateValue.parseTrack`, which `GridAutoValue` has a copy of.
fn parse_track(token: &str) -> Option<TrackSizingFunction> {
    if is_too_deep(token) {
        return None;
    }
    let args = |name: &str| token.strip_prefix(name)?.strip_suffix(')');
    match token {
        "auto" => return Some(TrackSizingFunction::AUTO),
        "min-content" => return Some(TrackSizingFunction::MIN_CONTENT),
        "max-content" => return Some(TrackSizingFunction::MAX_CONTENT),
        _ => {}
    }
    if let Some(fraction) = token.strip_suffix("fr") {
        return number(fraction).map(taffy::style_helpers::fr);
    }
    if let Some(args) = args("minmax(") {
        let [min, max] = tokens(args)[..] else {
            return None;
        };
        // A flexible minimum is none at all, and is `auto` in this half.
        return Some(TrackSizingFunction {
            min: parse_track(min)?.min,
            max: parse_track(max)?.max,
        });
    }
    if let Some(limit) = args("fit-content(") {
        let limit = Length::parse_definite(limit)?.to_definite()?;
        return Some(TrackSizingFunction::fit_content(limit));
    }
    Length::parse_definite(token)?.to_definite().map(Into::into)
}

/// `GridTemplateValue.trackToString`.
fn track_text(track: &TrackSizingFunction) -> String {
    let length = |raw: CompactLength| {
        let value = raw.value();
        // Taffy holds a fraction. Rounded, or `33.3%` comes back as `33.300003%`.
        let percent = (f64::from(value) * 1e6).round() / 1e4;
        match raw.tag() {
            CompactLength::LENGTH_TAG => format!("{value}px"),
            CompactLength::PERCENT_TAG => format!("{percent}%"),
            CompactLength::FR_TAG => format!("{value}fr"),
            CompactLength::MIN_CONTENT_TAG => "min-content".to_owned(),
            CompactLength::MAX_CONTENT_TAG => "max-content".to_owned(),
            CompactLength::FIT_CONTENT_PX_TAG => format!("fit-content({value}px)"),
            CompactLength::FIT_CONTENT_PERCENT_TAG => format!("fit-content({percent}%)"),
            _ => "auto".to_owned(),
        }
    };
    let (min, max) = (track.min.into_raw(), track.max.into_raw());
    // `1fr` and `fit-content(…)` are short for a pair whose minimum is `auto`.
    let is_short = min.is_auto() && (track.max.is_fr() || track.max.is_fit_content());
    if is_short || min == max {
        length(max)
    } else {
        format!("minmax({}, {})", length(min), length(max))
    }
}

/// `GridValue.parse` — `start / end`, or a start alone.
fn parse_grid_line(text: &str) -> Option<Line<GridPlacement>> {
    if text.is_empty() {
        return Some(Line {
            start: GridPlacement::Auto,
            end: GridPlacement::Auto,
        });
    }
    Some(match text.split_once('/') {
        Some((start, end)) => Line {
            start: parse_placement(start)?,
            end: parse_placement(end)?,
        },
        None => Line {
            start: parse_placement(text)?,
            end: GridPlacement::Auto,
        },
    })
}

/// `GridValue.parsePlacement`.
fn parse_placement(text: &str) -> Option<GridPlacement> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("auto") {
        return (!text.is_empty()).then_some(GridPlacement::Auto);
    }
    let bounded = |n: i64| {
        let is_near = n.unsigned_abs() <= u64::from(MAX_GRID_LINES);
        i16::try_from(n).ok().filter(|_| is_near)
    };
    // "header 2" is the second line of that name. What does not end in a number is all name.
    let named = |text: &str| {
        let mut words = text.split_whitespace();
        let first = words.next()?;
        Some(match words.next().map(|word| word.parse::<i64>()) {
            None => (first.to_owned(), 1),
            Some(Ok(nth)) => (first.to_owned(), bounded(nth)?),
            Some(Err(_)) => (text.to_owned(), 1),
        })
    };
    match text.split_once(char::is_whitespace) {
        Some((word, rest)) if word.eq_ignore_ascii_case("span") => {
            let rest = rest.trim();
            if let Ok(count) = rest.parse::<i64>() {
                let count = u16::try_from(bounded(count)?)
                    .ok()
                    .filter(|count| *count > 0)?;
                return Some(GridPlacement::Span(count));
            }
            let (name, count) = named(rest)?;
            Some(GridPlacement::NamedSpan(name, count.max(1).unsigned_abs()))
        }
        _ => {
            if let Ok(index) = text.parse::<i64>() {
                // There is no line zero.
                return bounded(index).filter(|index| *index != 0).map(line);
            }
            let (name, nth) = named(text)?;
            Some(GridPlacement::NamedLine(
                name,
                if nth == 0 { 1 } else { nth },
            ))
        }
    }
}

/// `GridValue.toString`.
fn grid_line_text(line: &Line<GridPlacement>) -> String {
    let placement = |placement: &GridPlacement| match placement {
        GridPlacement::Auto => "auto".to_owned(),
        GridPlacement::Line(line) => line.as_i16().to_string(),
        GridPlacement::NamedLine(name, 1) => name.clone(),
        GridPlacement::NamedLine(name, nth) => format!("{name} {nth}"),
        GridPlacement::Span(count) => format!("span {count}"),
        GridPlacement::NamedSpan(name, 1) => format!("span {name}"),
        GridPlacement::NamedSpan(name, count) => format!("span {name} {count}"),
    };
    match &line.end {
        GridPlacement::Auto => placement(&line.start),
        end => format!("{} / {}", placement(&line.start), placement(end)),
    }
}

/// `GridTemplateAreasValue.parse` — a quoted string per row, with a name or `.` per cell. `None`
/// when the rows differ in length.
fn parse_areas(text: &str) -> Option<Vec<GridTemplateArea<String>>> {
    let mut pieces: Vec<_> = text.split('"').collect();
    // What follows the last quote is outside, or was never closed.
    pieces.pop();
    let rows = pieces.into_iter().skip(1).step_by(2);
    let rows: Vec<Vec<&str>> = rows
        .map(|row| row.split_whitespace().collect())
        .filter(|row: &Vec<_>| !row.is_empty())
        .collect();
    let width = rows.first().map_or(0, Vec::len);
    if rows.iter().any(|row| row.len() != width) {
        return None;
    }
    let mut areas: Vec<GridTemplateArea<String>> = Vec::new();
    for (row, cells) in rows.iter().enumerate() {
        for (column, name) in cells.iter().enumerate() {
            if name.starts_with('.') || areas.iter().any(|area| area.name == *name) {
                continue;
            }
            // As far right and then as far down as the name goes, as `findAreaBounds` does.
            let across = cells[column..]
                .iter()
                .take_while(|cell| *cell == name)
                .count();
            let is_whole =
                |row: &&Vec<&str>| row[column..column + across].iter().all(|cell| cell == name);
            let down = rows[row..].iter().take_while(is_whole).count();
            // Lines count from one, and an area ends at the line after its last cell.
            let line = |at: usize| {
                u16::try_from(at + 1)
                    .ok()
                    .filter(|line| *line <= MAX_GRID_LINES)
            };
            areas.push(GridTemplateArea {
                name: (*name).to_owned(),
                row_start: line(row)?,
                row_end: line(row + down)?,
                column_start: line(column)?,
                column_end: line(column + across)?,
            });
        }
    }
    Some(areas)
}

/// `GridTemplateAreasValue.toString`.
fn areas_text(areas: &[GridTemplateArea<String>]) -> String {
    let name_at = |row: u16, column: u16| {
        let area = areas.iter().rfind(|area| {
            (area.row_start..area.row_end).contains(&row)
                && (area.column_start..area.column_end).contains(&column)
        });
        area.map_or(".", |area| area.name.as_str())
    };
    let rows = areas.iter().map(|area| area.row_end).max().unwrap_or(1);
    let columns = areas.iter().map(|area| area.column_end).max().unwrap_or(1);
    let rows = (1..rows).map(|row| {
        let cells: Vec<_> = (1..columns).map(|column| name_at(row, column)).collect();
        format!("\"{}\"", cells.join(" "))
    });
    join(rows)
}

// ---- transforms ----

/// `data.Transform2D` — where an element is drawn relative to where it was laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform2D {
    /// `Translate2D`: how far, in pixels or in percent of the element.
    pub translate: Point<Length>,
    /// The factor along each axis.
    pub scale: Vec2,
    /// Clockwise on screen, in degrees.
    pub rotation: f32,
    /// `Pivot` — what scale and rotation leave in place, as a fraction of the element.
    pub pivot: Vec2,
}

impl Default for Transform2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform2D {
    /// `Transform2D.identity()`.
    pub const IDENTITY: Self = Self {
        translate: Point {
            x: Length::ZERO,
            y: Length::ZERO,
        },
        scale: Vec2::ONE,
        rotation: 0.0,
        pivot: Vec2::splat(0.5),
    };

    /// `isIdentity` — whether it changes nothing, wherever its pivot is.
    pub fn is_identity(&self) -> bool {
        Self {
            pivot: Self::IDENTITY.pivot,
            ..*self
        } == Self::IDENTITY
    }

    /// `Transform2DValue.doCompute` — any of `translate`, `translateX`, `translateY`, `scale`,
    /// `scaleX`, `scaleY`, `rotate` and `pivot`. Anything else is skipped.
    pub fn parse(text: &str) -> Option<Self> {
        let mut transform = Self::IDENTITY;
        let mut rest = text;
        while let Some((before, after)) = rest.split_once('(') {
            let Some((args, after)) = after.split_once(')') else {
                break;
            };
            let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let name = before.trim_end().rsplit(|c| !is_word(c)).next();
            transform.apply(name.unwrap_or_default(), args)?;
            rest = after;
        }
        Some(transform)
    }

    /// One function of the list, over what the ones before it set.
    fn apply(&mut self, name: &str, text: &str) -> Option<()> {
        let args = text.split(|c: char| c == ',' || c.is_whitespace());
        let args: Vec<_> = args.filter(|arg| !arg.is_empty()).collect();
        let length = |at: usize| {
            args.get(at)
                .map_or(Some(Length::ZERO), |arg| Length::parse_definite(arg))
        };
        let factor = |at: usize, missing| args.get(at).map_or(Some(missing), |arg| number(arg));
        match name {
            "translate" => {
                self.translate = Point {
                    x: length(0)?,
                    y: length(1)?,
                }
            }
            "translateX" => {
                self.translate = Point {
                    x: length(0)?,
                    y: Length::ZERO,
                }
            }
            "translateY" => {
                self.translate = Point {
                    x: Length::ZERO,
                    y: length(0)?,
                }
            }
            "scale" => {
                let x = number(args.first()?)?;
                self.scale = Vec2::new(x, factor(1, x)?);
            }
            "scaleX" => self.scale = Vec2::new(factor(0, 1.0)?, 1.0),
            "scaleY" => self.scale = Vec2::new(1.0, factor(0, 1.0)?),
            "rotate" | "rotation" => {
                let angle = text.trim().to_ascii_lowercase();
                self.rotation = match angle.strip_suffix("rad") {
                    Some(radians) => number(radians)?.to_degrees(),
                    None => number(angle.strip_suffix("deg").unwrap_or(&angle))?,
                };
            }
            "pivot" => self.pivot = Vec2::new(factor(0, 0.0)?, factor(1, 0.0)?),
            _ => {}
        }
        Some(())
    }

    /// `pushPose` — the matrix for an element at `position` of this `size`. Its inverse is
    /// `inversePoint`.
    pub fn matrix(&self, position: Vec2, size: Vec2) -> Mat4 {
        let resolve = |length: Length, whole| length.resolve(whole).unwrap_or(0.0);
        let moved = Vec2::new(
            resolve(self.translate.x, size.x),
            resolve(self.translate.y, size.y),
        );
        let pivot = position + size * self.pivot;
        Mat4::from_translation((moved + pivot).extend(0.0))
            * Mat4::from_rotation_z(self.rotation.to_radians())
            * Mat4::from_scale(self.scale.extend(1.0))
            * Mat4::from_translation(-pivot.extend(0.0))
    }

    /// `Transform2D.interpolate`.
    pub fn lerp(&self, to: &Self, t: f32) -> Self {
        Self {
            translate: Point {
                x: self.translate.x.lerp(to.translate.x, t),
                y: self.translate.y.lerp(to.translate.y, t),
            },
            scale: self.scale.lerp(to.scale, t),
            rotation: lerp(self.rotation, to.rotation, t),
            pivot: self.pivot.lerp(to.pivot, t),
        }
    }
}

impl Display for Transform2D {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            translate,
            scale,
            rotation,
            pivot,
        } = self;
        let parts = [
            (translate != &Self::IDENTITY.translate)
                .then(|| format!("translate({}, {})", translate.x, translate.y)),
            (scale != &Self::IDENTITY.scale).then(|| format!("scale({}, {})", scale.x, scale.y)),
            (rotation != &Self::IDENTITY.rotation).then(|| format!("rotate({rotation}deg)")),
            (pivot != &Self::IDENTITY.pivot).then(|| format!("pivot({}, {})", pivot.x, pivot.y)),
        ];
        f.write_str(&join(parts.into_iter().flatten()))
    }
}

// ---- textures ----

/// `IGuiTexture`, as far as LSS can describe one: a shape and what is done to it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Texture {
    /// What is drawn.
    pub shape: TextureShape,
    /// `setColor`, ARGB. `None` leaves the shape its own, which for all of them is white.
    pub color: Option<i32>,
    /// `SpriteTexture.setWrapMode`.
    pub wrap: Option<WrapMode>,
    /// `TransformTexture.transform2D`.
    pub transform: Transform2D,
}

/// The `IGuiTexture` implementations LSS can name.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum TextureShape {
    /// `IGuiTexture.EMPTY`, written `empty`.
    #[default]
    Empty,
    /// `ColorRectTexture`, written as a colour.
    Fill,
    /// `ColorBorderTexture`: `border(width, color)`.
    Border(i32),
    /// `RectTexture`: `rect(color, radius, stroke, border color, corner segments)`.
    Rect(RectShape),
    /// `SDFRectTexture`: `sdf(color, radius, stroke, border color)`.
    Sdf(RectShape),
    /// `SpriteTexture`: `sprite(location, x, y, width, height, left, top, right, bottom, color, wrap)`.
    Sprite {
        /// The image.
        location: String,
        /// The part of it to draw, in pixels. `None` is all of it.
        region: Option<Rect>,
        /// How much of that is border, which is not stretched: left, top, right, bottom.
        border: [i32; 4],
    },
    /// `Icons.icon`: `icon(name)` or `icon(namespace, name)`.
    Icon {
        /// The mod it is from.
        namespace: String,
        /// Its name.
        name: String,
    },
    /// `ShaderTexture`: `shader(location)`.
    Shader(String),
    /// `VanillaSpriteTexture`: `vanilla-sprite(location)`.
    VanillaSprite(String),
    /// `GuiTextureGroup`: `group(texture, …)`, one over the other.
    Group(Vec<Texture>),
    /// A texture some resource provider has: `built-in(ui-mc:RECT)`, `file(…)`.
    Resource {
        /// Which provider, in lower case.
        provider: String,
        /// What it calls the texture.
        path: String,
    },
}

/// The fields `RectTexture` and `SDFRectTexture` share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectShape {
    /// The radius of each corner.
    pub radius: Vec4,
    /// The width of the outline.
    pub stroke: f32,
    /// The colour of the outline.
    pub border_color: i32,
    /// How many pieces a corner is made of. Only `RectTexture` has them.
    pub corner_segments: i32,
}

impl Default for RectShape {
    fn default() -> Self {
        Self {
            radius: Vec4::ZERO,
            stroke: 0.0,
            border_color: 0xff00_0000_u32 as i32,
            corner_segments: 8,
        }
    }
}

impl RectShape {
    fn lerp(&self, to: &Self, t: f32) -> Self {
        Self {
            radius: self.radius.lerp(to.radius, t),
            stroke: lerp(self.stroke, to.stroke, t),
            border_color: ColorUtils::blend_oklab_color(self.border_color, to.border_color, t),
            corner_segments: self.corner_segments,
        }
    }
}

impl Texture {
    /// `new ColorRectTexture(color)`.
    pub fn fill(color: i32) -> Self {
        Self {
            shape: TextureShape::Fill,
            color: Some(color),
            ..Self::default()
        }
    }

    /// `TextureValue.parseTexture` — a texture and what is done to it, as in
    /// `sprite(ldlib2:textures/gui/down.png) scale(0.6) color(#ddd)`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() || text.eq_ignore_ascii_case("empty") {
            return Some(Self::default());
        }
        if let Some(color) = color(text) {
            return Some(Self::fill(color));
        }
        if is_too_deep(text) {
            return None;
        }
        let calls = parse_calls(text)?;
        let ((name, args), modifiers) = calls.split_first()?;
        let mut texture = Self::parse_shape(&name.to_ascii_lowercase(), args)?;
        for (name, args) in modifiers {
            texture.modify(&name.to_ascii_lowercase(), args)?;
        }
        Some(texture)
    }

    /// `TextureValue.parseMainTexture`.
    fn parse_shape(name: &str, args: &str) -> Option<Self> {
        let args = split_args(args);
        let first = args.first().copied().filter(|arg| !arg.is_empty());
        let four = |from: usize| -> Option<[i32; 4]> {
            let args = args.get(from..from + 4)?.iter().map(|arg| arg.parse().ok());
            args.collect::<Option<Vec<_>>>()?.try_into().ok()
        };
        let mut texture = Self::default();
        texture.shape = match name {
            // One that does not parse is left out.
            "group" => {
                TextureShape::Group(args.iter().filter_map(|arg| Self::parse(arg)).collect())
            }
            "border" => {
                let [width, tint] = args[..] else {
                    return None;
                };
                texture.color = Some(color(tint)?);
                TextureShape::Border(width.parse().ok()?)
            }
            "sprite" => {
                let region = match args.len() {
                    0..=4 => None,
                    _ => {
                        let [x, y, width, height] = four(1)?;
                        // `Rect` adds these up.
                        x.checked_add(width).and(y.checked_add(height))?;
                        Some(Rect::of_relative(x, y, width, height))
                    }
                };
                let border = if args.len() > 8 { four(5)? } else { [0; 4] };
                if let Some(tint) = args.get(9) {
                    texture.color = Some(color(tint)?);
                }
                if let Some(wrap) = args.get(10) {
                    texture.wrap = Some(WrapMode::from_keyword(wrap)?);
                }
                TextureShape::Sprite {
                    location: identifier(first?)?,
                    region,
                    border,
                }
            }
            "icon" => {
                let (namespace, name) = match args[..] {
                    [] => return None,
                    [name] => ("ldlib2", name),
                    [namespace, name, ..] => (namespace, name),
                };
                if namespace.is_empty() || name.is_empty() {
                    return None;
                }
                TextureShape::Icon {
                    namespace: namespace.to_owned(),
                    name: name.to_owned(),
                }
            }
            "rect" | "sdf" => {
                texture.color = Some(color(first?)?);
                let mut shape = RectShape::default();
                let radii = args
                    .get(1)
                    .copied()
                    .unwrap_or_default()
                    .split_whitespace()
                    .map(number);
                match radii.collect::<Option<Vec<_>>>()?[..] {
                    [all] => shape.radius = Vec4::splat(all),
                    [a, b, c, d] => shape.radius = Vec4::new(a, b, c, d),
                    _ => {}
                }
                if let Some(stroke) = args.get(2) {
                    shape.stroke = number(stroke)?;
                }
                if let Some(tint) = args.get(3) {
                    shape.border_color = color(tint)?;
                }
                if name == "sdf" {
                    TextureShape::Sdf(shape)
                } else {
                    if let Some(segments) = args.get(4) {
                        shape.corner_segments = segments.parse().ok()?;
                    }
                    TextureShape::Rect(shape)
                }
            }
            "shader" => TextureShape::Shader(identifier(first?)?),
            "vanilla-sprite" => TextureShape::VanillaSprite(identifier(first?)?),
            // These go after a texture and are none. No provider is called that.
            "color" | "wrap" | "wrap-mode" | "scale" | "rotate" | "rotation" | "translate" => {
                return None;
            }
            provider => TextureShape::Resource {
                provider: provider.to_owned(),
                path: first?.to_owned(),
            },
        };
        Some(texture)
    }

    /// The rest of `TextureValue.parseTextureWithTransforms`.
    fn modify(&mut self, name: &str, args: &str) -> Option<()> {
        match name {
            "color" => {
                let args = split_args(args);
                let channel = |at: usize| args[at].parse().ok();
                let tint = match args.len() {
                    1 => color(args[0]),
                    3 => Some(ColorUtils::color(
                        255,
                        channel(0)?,
                        channel(1)?,
                        channel(2)?,
                    )),
                    4 => Some(ColorUtils::color(
                        channel(0)?,
                        channel(1)?,
                        channel(2)?,
                        channel(3)?,
                    )),
                    _ => None,
                };
                if let Some(tint) = tint {
                    self.recolor(&|_| tint);
                }
            }
            "wrap" | "wrap-mode" => {
                let wrap = WrapMode::from_keyword(args)?;
                let may_be_sprite = matches!(
                    self.shape,
                    TextureShape::Sprite { .. }
                        | TextureShape::Icon { .. }
                        | TextureShape::Resource { .. }
                );
                if may_be_sprite {
                    self.wrap = Some(wrap);
                }
            }
            _ => self.transform.apply(name, args)?,
        }
        Some(())
    }

    /// `setColor`, which a group passes on to its members, given the colour there was.
    pub(crate) fn recolor(&mut self, recolored: &impl Fn(i32) -> i32) {
        match &mut self.shape {
            TextureShape::Empty => {}
            TextureShape::Group(members) => {
                members
                    .iter_mut()
                    .for_each(|member| member.recolor(recolored));
            }
            _ => self.color = Some(recolored(self.color.unwrap_or(-1))),
        }
    }

    /// `IGuiTexture.interpolate`. Two of the same drawn shape mix, and any other pair is this one with
    /// `to` fading in over it.
    ///
    /// Java fades by replacing the colour of `to` with grey, except for one sprite over another, whose
    /// colour it scales. All of them are scaled here, so that a red panel arrives red.
    pub fn interpolate(&self, to: &Self, t: f32) -> Self {
        use TextureShape::{Border, Fill, Group, Rect, Sdf};
        let shape = match (&self.shape, &to.shape) {
            (Fill, Fill) => Fill,
            (Border(a), Border(b)) => Border(((1.0 - t) * *a as f32 + t * *b as f32) as i32),
            (Rect(a), Rect(b)) => Rect(a.lerp(b, t)),
            (Sdf(a), Sdf(b)) => Sdf(a.lerp(b, t)),
            _ => {
                let mut over = to.clone();
                over.recolor(&|color| {
                    let [alpha, red, green, blue] = [
                        ColorUtils::alpha,
                        ColorUtils::red,
                        ColorUtils::green,
                        ColorUtils::blue,
                    ]
                    .map(|channel| channel(color) * t);
                    ColorUtils::color_f(alpha, red, green, blue)
                });
                return Self {
                    shape: Group(vec![self.clone(), over]),
                    ..Self::default()
                };
            }
        };
        let (from, into) = (self.color.unwrap_or(-1), to.color.unwrap_or(-1));
        Self {
            shape,
            color: Some(ColorUtils::blend_oklab_color(from, into, t)),
            wrap: None,
            transform: self.transform.lerp(&to.transform, t),
        }
    }
}

impl Display for Texture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let own = self.color.unwrap_or(-1);
        let rect = |f: &mut fmt::Formatter<'_>, name: &str, shape: &RectShape| {
            let RectShape {
                radius,
                stroke,
                border_color,
                ..
            } = shape;
            let [a, b, c, d] = radius.to_array();
            write!(
                f,
                "{name}(#{own:08x}, {a} {b} {c} {d}, {stroke}, #{border_color:08x}"
            )
        };
        // These say their colour themselves, and the rest have it added.
        let mut is_colored = true;
        match &self.shape {
            TextureShape::Empty => return f.write_str("empty"),
            TextureShape::Fill => return write!(f, "#{own:08x}"),
            TextureShape::Border(width) => write!(f, "border({width}, #{own:08x})")?,
            TextureShape::Rect(shape) => {
                rect(f, "rect", shape)?;
                write!(f, ", {})", shape.corner_segments)?;
            }
            TextureShape::Sdf(shape) => {
                rect(f, "sdf", shape)?;
                f.write_str(")")?;
            }
            shape => {
                is_colored = false;
                match shape {
                    TextureShape::Sprite {
                        location,
                        region: Some(region),
                        border: [l, t, r, b],
                    } => {
                        let (at, size) = (region.to_left_up(), region.size());
                        let (x, y, width, height) = (at.x, at.y, size.width, size.height);
                        write!(
                            f,
                            "sprite({location}, {x}, {y}, {width}, {height}, {l}, {t}, {r}, {b})"
                        )?;
                    }
                    TextureShape::Sprite { location, .. } => write!(f, "sprite({location})")?,
                    TextureShape::Icon { namespace, name } => {
                        write!(f, "icon({namespace}, {name})")?
                    }
                    TextureShape::Shader(location) => write!(f, "shader({location})")?,
                    TextureShape::VanillaSprite(location) => {
                        write!(f, "vanilla-sprite({location})")?
                    }
                    TextureShape::Resource { provider, path } => write!(f, "{provider}({path})")?,
                    TextureShape::Group(members) => {
                        let members: Vec<_> = members.iter().map(Texture::to_string).collect();
                        write!(f, "group({})", members.join(", "))?;
                    }
                    _ => {}
                }
            }
        }
        if let (Some(color), false) = (self.color, is_colored) {
            write!(f, " color(#{color:08x})")?;
        }
        if let Some(wrap) = self.wrap {
            write!(f, " wrap({})", wrap.keyword())?;
        }
        if self.transform != Transform2D::IDENTITY {
            write!(f, " {}", self.transform)?;
        }
        Ok(())
    }
}

/// `TextureValue.tokenizeFunctions` — the leading run of `name(args)`. `None` when a parenthesis is
/// never closed.
fn parse_calls(text: &str) -> Option<Vec<(&str, &str)>> {
    let mut calls = Vec::new();
    let mut rest = text.trim_start();
    while rest.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'));
        let (name, after) = rest.split_at(end.unwrap_or(rest.len()));
        let Some(args) = after.trim_start().strip_prefix('(') else {
            break;
        };
        let mut depth = 1;
        let (close, _) = args.char_indices().find(|(_, c)| {
            depth += match c {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            depth == 0
        })?;
        calls.push((name, args[..close].trim()));
        rest = args[close + 1..].trim_start();
    }
    Some(calls)
}

/// `TextureValue.splitTopLevelArgs` — at the commas outside parentheses.
fn split_args(text: &str) -> Vec<&str> {
    let mut depth = 0_i32;
    let mut args: Vec<_> = text
        .split(|c| {
            match c {
                '(' => depth += 1,
                ')' => depth = (depth - 1).max(0),
                _ => {}
            }
            c == ',' && depth == 0
        })
        .map(str::trim)
        .collect();
    args.pop_if(|last| last.is_empty());
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Eases;
    use crate::utils::animation::Animation;

    fn read(kind: ValueKind, text: &str) -> Option<StyleValue> {
        kind.read(&json!(text))
    }

    fn texture(text: &str) -> Texture {
        Texture::parse(text).unwrap_or_else(|| panic!("{text} is a texture"))
    }

    /// Asserts what a text reads as, and that it survives being written and read again.
    #[track_caller]
    fn expect(kind: ValueKind, text: &str, value: impl Into<StyleValue>) {
        let value = value.into();
        assert_eq!(read(kind, text).as_ref(), Some(&value), "{text}");
        assert!(kind.accepts(&value), "{text}");
        assert_eq!(kind.read(&value.to_json()), Some(value), "{text}");
    }

    /// Asserts that a text is read, and comes back out as `written`.
    #[track_caller]
    fn expect_text(kind: ValueKind, text: &str, written: &str) {
        let value = read(kind, text).unwrap_or_else(|| panic!("{text} is malformed"));
        assert_eq!(value.to_json(), json!(written));
        assert_eq!(read(kind, written), Some(value), "{written}");
    }

    #[test]
    fn scalars_read_as_java_reads_them() {
        expect(ValueKind::Bool, " TRUE ", true);
        expect(ValueKind::Bool, "yes", false);
        expect(ValueKind::Int, "-12", -12);
        expect(ValueKind::Float, "0.5f", 0.5_f32);
        expect(ValueKind::Double, "0.1", 0.1_f64);
        expect(ValueKind::OptionalFloat, "Undefined", None::<f32>);
        expect(ValueKind::OptionalFloat, "2", Some(2.0));
        expect(ValueKind::Color, "#fff", StyleValue::Color(-1));
        expect(
            ValueKind::Color,
            "rgb(1, 2, 3)",
            StyleValue::Color(0xff01_0203_u32 as i32),
        );
        expect(
            ValueKind::Text,
            "text_field.empty",
            "text_field.empty".to_owned(),
        );
        expect(
            ValueKind::Tooltips,
            "a.tip",
            StyleValue::Tooltips(vec!["a.tip".to_owned()]),
        );
        expect(
            ValueKind::Identifier,
            "uniform",
            StyleValue::Identifier("minecraft:uniform".into()),
        );
        expect(
            ValueKind::Identifier,
            "ldlib2:a/b.ttf",
            StyleValue::Identifier("ldlib2:a/b.ttf".into()),
        );
        expect(
            ValueKind::Custom,
            "anything",
            StyleValue::Custom(json!("anything")),
        );
    }

    #[test]
    fn malformed_values_are_none() {
        for (kind, text) in [
            (ValueKind::Int, "1.5"),
            (ValueKind::Int, "99999999999"),
            (ValueKind::Float, "wide"),
            (ValueKind::Float, "NaN"),
            (ValueKind::Float, "inf"),
            (ValueKind::OptionalFloat, ""),
            (ValueKind::Color, "#é1"),
            (ValueKind::Color, "red"),
            (ValueKind::Identifier, "Not An Id"),
            (ValueKind::Identifier, "a:"),
            (ValueKind::Keyword(LayoutDisplay::NAMES), "inline"),
            (ValueKind::Length, "10em"),
            (ValueKind::DefiniteSize, "auto"),
            (ValueKind::LengthSize, "10px wide"),
            (ValueKind::LengthRect, "1 2 3 4 5"),
            (ValueKind::GridLine, "1 / "),
            (ValueKind::GridLine, "0"),
            (ValueKind::GridLine, "span 0"),
            (ValueKind::GridLine, "40000"),
            (ValueKind::GridLine, "span 40000"),
            (ValueKind::GridTemplate, "10px junk"),
            (ValueKind::GridTemplate, "[] 1fr"),
            (ValueKind::GridTemplate, "repeat(0, 1fr)"),
            (ValueKind::GridTemplate, "repeat(2)"),
            (ValueKind::GridTemplate, "repeat(9000, 1fr 1fr)"),
            (ValueKind::GridTemplate, "minmax(1px)"),
            (ValueKind::GridAreas, r#""a b" "a""#),
            (ValueKind::Transform, "scale()"),
            (ValueKind::Transform, "rotate(left)"),
            (ValueKind::Transform, "rotate(45 90)"),
            (ValueKind::Texture, "border(4)"),
            (ValueKind::Texture, "border(4, reddish)"),
            (ValueKind::Texture, "rect(reddish)"),
            (ValueKind::Texture, "sprite(a.png, 1, 2, 3, x)"),
            (ValueKind::Texture, "sprite(a.png, 2147483647, 0, 1, 1)"),
            (ValueKind::Texture, "sprite(a.png) wrap(around)"),
            (ValueKind::Texture, "group(built-in(a)"),
            (ValueKind::Texture, "built-in(,)"),
            (ValueKind::Texture, "icon(,)"),
            // Twice in the shipped sheets, where it does nothing.
            (ValueKind::Texture, "color(#8b8b8b)"),
            (ValueKind::Texture, "reddish"),
        ] {
            assert_eq!(read(kind, text), None, "{kind:?} from {text:?}");
        }
    }

    #[test]
    fn nesting_is_bounded_instead_of_overflowing_the_stack() {
        for (kind, open, inner, close) in [
            (ValueKind::Texture, "group(", "empty", ")"),
            (ValueKind::GridTemplate, "minmax(", "1px", ", 1px)"),
            (ValueKind::GridAuto, "minmax(", "1px", ", 1px)"),
            (ValueKind::Transform, "scale(", "1", ")"),
        ] {
            let nested = |depth| format!("{}{inner}{}", open.repeat(depth), close.repeat(depth));
            let deep = read(kind, &nested(100_000));
            // Java leaves a track it cannot read out of this one.
            let empty = Some(StyleValue::GridAuto(Vec::new()));
            assert!(deep.is_none() || deep == empty, "{kind:?}");
            assert!(read(kind, &nested(1)).is_some(), "{kind:?}");
        }
        assert!(
            Texture::parse(&format!("{}empty{}", "group(".repeat(32), ")".repeat(32))).is_some()
        );
        assert!(
            Texture::parse(&format!("{}empty{}", "group(".repeat(33), ")".repeat(33))).is_none()
        );
    }

    #[test]
    fn json_of_another_type_is_refused() {
        assert_eq!(ValueKind::Bool.read(&json!(1)), None);
        assert_eq!(ValueKind::Int.read(&json!(1.5)), None);
        assert_eq!(ValueKind::Texture.read(&json!({"type": "empty"})), None);
        assert_eq!(ValueKind::Tooltips.read(&json!(["a", 1])), None);
        assert_eq!(
            ValueKind::Length.read(&json!(4)),
            Some(Length::Px(4.0).into())
        );
        assert!(!ValueKind::Color.accepts(&StyleValue::Int(1)));
        assert!(!ValueKind::DefiniteSize.accepts(&StyleValue::LengthSize(Size::default())));
        assert!(!ValueKind::Keyword(LayoutDisplay::NAMES).accepts(&StyleValue::Keyword("row")));
    }

    #[test]
    fn keywords_ignore_case_and_word_breaks() {
        for text in ["no-wrap", "NO_WRAP", "nowrap", "No Wrap"] {
            expect(ValueKind::Keyword(FlexWrap::NAMES), text, FlexWrap::NoWrap);
        }
        assert_eq!(Option::<AlignItems>::from_keyword("AUTO"), Some(None));
        assert_eq!(Some(AlignItems::FlexEnd).keyword(), "flex-end");
        assert_eq!(GridAutoFlow::from_keyword("dense"), None);
    }

    #[test]
    fn lengths_read_in_every_unit() {
        let kind = ValueKind::Length;
        expect(kind, "", Length::Auto);
        expect(kind, "10", Length::Px(10.0));
        expect(kind, "-1.5PX", Length::Px(-1.5));
        expect(kind, "33.3%", Length::Percent(33.3));
        expect(kind, "fit-content", Length::FitContent);
        expect_text(ValueKind::LengthSize, "auto 50%", "auto 50%");
        expect_text(ValueKind::DefiniteSize, "4", "4px");
        // Clockwise from the top.
        let [top, right, bottom, left] = [1.0, 2.0, 3.0, 4.0].map(Length::Px);
        expect(
            ValueKind::LengthRect,
            "1 2 3 4",
            Edges {
                left,
                right,
                top,
                bottom,
            },
        );
        for (text, written) in [
            ("1 1 1 1", "1px"),
            ("1 2 1 2", "1px 2px"),
            ("1 2 3 2", "1px 2px 3px"),
        ] {
            expect_text(ValueKind::LengthRect, text, written);
        }
    }

    #[test]
    fn lengths_convert_to_what_taffy_can_hold() {
        assert_eq!(
            Length::Percent(50.0).to_dimension(),
            Some(Dimension::percent(0.5))
        );
        assert_eq!(Length::Auto.to_dimension(), Some(Dimension::auto()));
        assert_eq!(Length::Auto.to_definite(), None);
        assert_eq!(Length::Stretch.to_dimension(), None);
        assert_eq!(Length::Percent(25.0).resolve(80.0), Some(20.0));
    }

    #[test]
    fn grid_placements_read_and_write_back() {
        for (text, written) in [
            ("", "auto"),
            ("2", "2"),
            ("1 / -1", "1 / -1"),
            ("SPAN 2", "span 2"),
            ("header 2 / span footer", "header 2 / span footer"),
            ("span header 3", "span header 3"),
            ("header 0", "header"),
        ] {
            expect_text(ValueKind::GridLine, text, written);
        }
    }

    #[test]
    fn grid_templates_read_and_write_back() {
        for (text, written) in [
            ("", ""),
            ("100px 1fr auto", "100px 1fr auto"),
            ("[start a] 33.3% [end]", "[start a] 33.3% [end]"),
            (
                "minmax(10px, 1fr) fit-content(50%)",
                "minmax(10px, 1fr) fit-content(50%)",
            ),
            ("repeat(3, 1fr, 20)", "repeat(3, 1fr 20px)"),
            ("30 repeat(2, [c] 10)", "30px repeat(2, [c] 10px)"),
            (
                "repeat(auto-fill, [a] minmax(10px, 1fr) [b]) 5px",
                "repeat(auto-fill, [a] minmax(10px, 1fr) [b]) 5px",
            ),
        ] {
            expect_text(ValueKind::GridTemplate, text, written);
        }
        expect_text(
            ValueKind::GridAuto,
            "10px junk max-content",
            "10px max-content",
        );
    }

    #[test]
    fn grid_areas_are_bounded_by_lines_counted_from_one() {
        let text = r#""head head ." "nav main main" "nav main main""#;
        let Some(StyleValue::GridAreas(areas)) = read(ValueKind::GridAreas, text) else {
            panic!("{text} is malformed");
        };
        let bounds: Vec<_> = areas
            .iter()
            .map(|a| {
                (
                    a.name.as_str(),
                    a.row_start,
                    a.row_end,
                    a.column_start,
                    a.column_end,
                )
            })
            .collect();
        assert_eq!(
            bounds,
            [
                ("head", 1, 2, 1, 3),
                ("nav", 2, 4, 1, 2),
                ("main", 2, 4, 2, 4)
            ]
        );
        expect_text(ValueKind::GridAreas, text, text);
        expect(
            ValueKind::GridAreas,
            r#""unclosed"#,
            StyleValue::GridAreas(vec![]),
        );
    }

    #[test]
    fn transforms_read_every_function() {
        let kind = ValueKind::Transform;
        expect(kind, "none", Transform2D::IDENTITY);
        let text = "translate(10px, 50%) scale(2), rotate(90deg) wobble(3) pivot(0, 1)";
        expect(
            kind,
            text,
            Transform2D {
                translate: Point {
                    x: Length::Px(10.0),
                    y: Length::Percent(50.0),
                },
                scale: Vec2::splat(2.0),
                rotation: 90.0,
                pivot: Vec2::new(0.0, 1.0),
            },
        );
        // As shipped in `modern.lss`.
        let up = Transform2D::parse("translateY(-1)").unwrap();
        assert_eq!(up.translate.y, Length::Px(-1.0));
        assert!(
            (Transform2D::parse("rotate(3.1415927rad)").unwrap().rotation - 180.0).abs() < 1e-3
        );
        let turned = Transform2D::parse("rotate(3.1415927 rad)").unwrap();
        assert!((turned.rotation - 180.0).abs() < 1e-3);
        assert!(Transform2D::parse("pivot(0, 0)").unwrap().is_identity());
        // Java tells `translateX` from this.
        expect(kind, "TRANSLATE(3, 3)", Transform2D::IDENTITY);
    }

    #[test]
    fn a_transform_turns_about_its_pivot_then_moves() {
        let transform = Transform2D::parse("translate(50%, 0) rotate(90) scale(2, 1)").unwrap();
        let matrix = transform.matrix(Vec2::new(100.0, 100.0), Vec2::new(20.0, 40.0));
        let at = |x: f32, y: f32| {
            matrix
                .transform_point3(Vec2::new(x, y).extend(0.0))
                .truncate()
        };
        // The centre only moves, by half of 20. Its right edge is 10 away, doubled, and turned down.
        assert!(at(110.0, 120.0).abs_diff_eq(Vec2::new(120.0, 120.0), 1e-3));
        assert!(at(120.0, 120.0).abs_diff_eq(Vec2::new(120.0, 140.0), 1e-3));
    }

    #[test]
    fn textures_from_the_shipped_sheets_read_and_write_back() {
        for (text, written) in [
            ("empty", "empty"),
            ("#af00ff00", "#af00ff00"),
            ("rgb(255, 0, 0)", "#ffff0000"),
            (
                "built-in(ui-mc:RECT_3) color(#dddddd)",
                "built-in(ui-mc:RECT_3) color(#ffdddddd)",
            ),
            (
                "sprite(ldlib2:textures/gui/down.png) scale(0.6)",
                "sprite(ldlib2:textures/gui/down.png) scale(0.6, 0.6)",
            ),
            (
                "group(built-in(ui-mc:RECT_1), rect(#af00ff00) scale(0.9, 0.8))",
                "group(built-in(ui-mc:RECT_1), rect(#af00ff00, 0 0 0 0, 0, #ff000000, 8) scale(0.9, 0.8))",
            ),
            (
                "sdf(#222, 4, 1, #333)",
                "sdf(#ff222222, 4 4 4 4, 1, #ff333333)",
            ),
            (
                "border(2, #fff) rotate(45)",
                "border(2, #ffffffff) rotate(45deg)",
            ),
            ("icon(replay)", "icon(ldlib2, replay)"),
            ("shader(a)", "shader(minecraft:a)"),
            (
                "sprite(a.png, 1, 2, 3, 4, 5, 6, 7, 8, #fff, mirrored_repeat)",
                "sprite(minecraft:a.png, 1, 2, 3, 4, 5, 6, 7, 8) color(#ffffffff) wrap(mirrored-repeat)",
            ),
        ] {
            expect_text(ValueKind::Texture, text, written);
        }
    }

    #[test]
    fn a_color_reaches_the_members_of_a_group() {
        let group = texture("group(#ffffff, empty, sprite(a.png)) color(128, 1, 2, 3)");
        assert_eq!(
            group.to_string(),
            "group(#80010203, empty, sprite(minecraft:a.png) color(#80010203))"
        );
        // A fill has nothing to wrap.
        assert_eq!(texture("rect(#fff) wrap(repeat)").wrap, None);
    }

    #[test]
    fn interpolation_is_exact_at_the_ends_and_mixes_between() {
        for (kind, from, to, middle) in [
            (ValueKind::Int, "1", "2", "2"),
            (ValueKind::Int, "-1", "-2", "-1"),
            (ValueKind::Float, "0.25", "0.75", "0.5"),
            (ValueKind::OptionalFloat, "1", "3", "2"),
            (ValueKind::OptionalFloat, "1", "undefined", "undefined"),
            (ValueKind::Color, "#00000000", "#ff000000", "#7f000000"),
            (ValueKind::Length, "10", "20", "15"),
            (ValueKind::Length, "10", "50%", "50%"),
            (ValueKind::DefiniteSize, "0 0%", "10 10%", "5 5%"),
            (ValueKind::LengthRect, "auto 0", "4 8", "4 4"),
            (
                ValueKind::Transform,
                "translate(0, 0)",
                "translate(2, 4) scale(3)",
                "translate(1, 2) scale(2)",
            ),
            (ValueKind::Bool, "false", "true", "true"),
            (ValueKind::GridLine, "1", "3", "3"),
            (
                ValueKind::Texture,
                "border(2, #fff)",
                "border(6, #fff)",
                "border(4, #fff)",
            ),
            (
                ValueKind::Texture,
                "sdf(#fff, 2, 1, #fff)",
                "sdf(#fff, 4, 3, #fff)",
                "sdf(#fff, 3, 2, #fff)",
            ),
        ] {
            let [from, to, middle] = [from, to, middle].map(|text| read(kind, text).unwrap());
            assert_eq!(from.interpolate(&to, 0.0), from);
            assert_eq!(from.interpolate(&to, 1.0), to);
            assert_eq!(from.interpolate(&to, 0.5), middle, "{from:?} to {to:?}");
        }
        // `from + (to - from) * 1` is not always `to`, and a transition has to arrive.
        let (from, to) = (StyleValue::Float(1e8), StyleValue::Float(0.1));
        assert_eq!(from.interpolate(&to, 1.0), to);
        // The jump is at a half, not after it.
        let (off, on) = (StyleValue::Bool(false), StyleValue::Bool(true));
        assert_eq!(off.interpolate(&on, 0.49), off);
    }

    #[test]
    fn unlike_textures_fade_one_over_the_other() {
        let mixed = texture("built-in(a)").interpolate(&texture("#ff8000"), 0.5);
        assert_eq!(mixed, texture("group(built-in(a), #7f7f4000)"));
    }

    #[test]
    fn transitions_keep_an_ease_and_a_delay() {
        let Some(StyleValue::Transition(transition)) = read(
            ValueKind::Transition,
            "opacity 0.3 quad_in 0.1, width  2 , junk, color soon",
        ) else {
            panic!("a transition never fails");
        };
        let timing = |duration, delay, ease| {
            Some(Animation {
                duration,
                delay,
                ease,
            })
        };
        assert_eq!(transition.get("opacity"), timing(0.3, 0.1, Eases::QUAD_IN));
        assert_eq!(transition.get("width"), timing(2.0, 0.0, Eases::LINEAR));
        assert_eq!(transition.get("color"), None);
        expect_text(ValueKind::Transition, "width 2", "width 2 LINEAR 0");
    }
}
