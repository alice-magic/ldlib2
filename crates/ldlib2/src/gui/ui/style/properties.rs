//! `gui.ui.style.properties`, `Property` and `PropertyRegistry` — what a stylesheet can set.
//!
//! None of Java's eighteen property classes is a type here. Each fixes a parser, a codec, whether the
//! property may transition and how, and all four follow from its [`ValueKind`]. What is left of a
//! class is an entry of the table at the end of this file.
//!
//! | Java | Rust |
//! |---|---|
//! | `ColorProperty`, `DimensionProperty`, `LPAProperty`, `GridProperty`, and so on | a [`Property`] of that kind |
//! | `FloatProperty`, `IntProperty` | the same, with a [`range`](Property::range) |
//! | `EnumProperty` | the same, with [`candidates`](Property::candidates) |
//! | `TransitionProperty.shouldTriggerTransition` | [`triggers_transition`](super::animation::triggers_transition) |
//! | `static final Property<Float> OPACITY` | [`PropertyRegistry::OPACITY`], a [`PropertyId`] |
//! | `LayoutProperties`, a class of its own in `ui.layout` | the first entries of the same table |
//!
//! # Deviations
//!
//! - The registry is a value to hold, as [`AccessorRegistries`](crate::syncdata::AccessorRegistries)
//!   is, and not a static map that fills up as classes load. Ids are places in it, so those of the
//!   built-in properties are constants.
//! - The listeners Java keeps on a property, for all elements at once, are on the
//!   [`StyleBag`](super::engine::StyleBag) of each element.
//! - `createConfigurator` and the icons of an `EnumProperty` build widgets, and are not here. What
//!   they read is: the range, the candidates and the name to look up.
//! - `step`, how far the mouse wheel turns a number, was never set to anything but its default.

use std::collections::HashMap;

use serde_json::Value;
use taffy::{
    AlignContent, AlignItems, Display, FlexDirection, FlexWrap, GridAutoFlow, GridPlacement, Line,
    Position, Rect as Edges, Size,
};

use super::animation::Transition;
use super::engine::ValueParser;
use super::values::{
    GridTemplate, LayoutDirection, Length, StyleKeyword, StyleValue, Texture, Transform2D,
    ValueKind,
};
use crate::math::Range;

/// `Property.id` — a property's place in its [`PropertyRegistry`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PropertyId(usize);

impl PropertyId {
    /// The place as a number, to index by.
    pub fn index(self) -> usize {
        self.0
    }
}

/// `Property<VALUE>` — a name LSS knows, and what goes with it.
#[derive(Clone, Debug)]
pub struct Property {
    name: String,
    kind: ValueKind,
    initial: StyleValue,
    parser: ValueParser,
    range: Option<Range>,
    candidates: &'static [&'static str],
}

impl Property {
    /// `Property.of(name, …)`. Every value it takes is of this kind, `initial` included: see
    /// [`PropertyRegistry::register`].
    pub fn new(name: impl Into<String>, kind: ValueKind, initial: impl Into<StyleValue>) -> Self {
        Self {
            name: name.into(),
            kind,
            initial: initial.into(),
            parser: |raw| Some(Value::String(raw.to_owned())),
            range: None,
            candidates: match kind {
                ValueKind::Keyword(names) => names,
                _ => &[],
            },
        }
    }

    /// The `valueParser` argument, for LSS text only the property understands. What it returns is
    /// read as the property's kind, which for a type of your own is [`ValueKind::Custom`].
    pub fn with_parser(self, parser: ValueParser) -> Self {
        Self { parser, ..self }
    }

    /// `setRange`. `setMin` and `setMax` leave the other end at the largest `f32`.
    pub fn between(self, min: f32, max: f32) -> Self {
        let range = Range::of_f64(min.into(), max.into());
        Self {
            range: Some(range),
            ..self
        }
    }

    /// `EnumProperty.setCandidates`.
    pub fn offering(self, candidates: &'static [&'static str]) -> Self {
        Self { candidates, ..self }
    }

    /// `name`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// `type`.
    pub fn kind(&self) -> ValueKind {
        self.kind
    }

    /// `initialValue` — what it is where nothing sets it.
    pub fn initial(&self) -> &StyleValue {
        &self.initial
    }

    /// `min` and `max`, for a configurator to offer. A stylesheet may leave them, as in Java.
    pub fn range(&self) -> Option<Range> {
        self.range
    }

    /// `candidates`, the keywords for a configurator to offer. A stylesheet may use the others too.
    pub fn candidates(&self) -> &'static [&'static str] {
        self.candidates
    }

    /// `getConfigName` — the translation key of its label.
    pub fn config_name(&self) -> String {
        format!("property.{}", self.name)
    }

    /// `isAllowTransition`.
    pub fn allows_transition(&self) -> bool {
        self.kind.allows_transition()
    }

    /// `valueParser.parse(raw).compute()` — `None` when it is malformed.
    pub fn parse(&self, raw: &str) -> Option<StyleValue> {
        self.narrow(&(self.parser)(raw)?)
    }

    /// `codec.parse` — the value in a piece of JSON, which may also be LSS text.
    pub fn narrow(&self, value: &Value) -> Option<StyleValue> {
        self.kind.read(value)
    }
}

/// `PropertyRegistry` — every property there is, by name and by id.
#[derive(Clone, Debug, Default)]
pub struct PropertyRegistry {
    properties: Vec<Property>,
    by_name: HashMap<String, PropertyId>,
}

impl PropertyRegistry {
    /// `PropertyRegistry.init()` — the properties LDLib2 itself has.
    pub fn with_builtins() -> Self {
        let mut registry = Self::default();
        for property in builtins() {
            registry.register(property);
        }
        registry
    }

    /// `register`. `None`, where Java throws, when the name is taken. Also when the initial value is
    /// not of the property's kind, which would not have compiled there.
    pub fn register(&mut self, property: Property) -> Option<PropertyId> {
        if self.by_name.contains_key(&property.name) || !property.kind.accepts(&property.initial) {
            return None;
        }
        let id = PropertyId(self.properties.len());
        self.by_name.insert(property.name.clone(), id);
        self.properties.push(property);
        Some(id)
    }

    /// `byName`.
    pub fn by_name(&self, name: &str) -> Option<PropertyId> {
        self.by_name.get(name).copied()
    }

    /// `byId`.
    pub fn get(&self, id: PropertyId) -> Option<&Property> {
        self.properties.get(id.0)
    }

    /// `all`, in the order they were registered.
    pub fn all(&self) -> impl Iterator<Item = (PropertyId, &Property)> {
        self.properties
            .iter()
            .enumerate()
            .map(|(at, property)| (PropertyId(at), property))
    }
}

/// Keywords whose Java enums belong to widgets, which will bring their own type with them.
mod names {
    pub const FILL_DIRECTION: &[&str] = &[
        "left-to-right",
        "right-to-left",
        "up-to-down",
        "down-to-up",
        "always-full",
    ];
    pub const SCROLLER_MODE: &[&str] = &["horizontal", "vertical", "both"];
    pub const SCROLL_DISPLAY: &[&str] = &["auto", "always", "never"];
    pub const ITEM_HEIGHT_MODE: &[&str] = &["fixed", "variable"];
    pub const HORIZONTAL: &[&str] = &["left", "center", "right"];
    pub const VERTICAL: &[&str] = &["top", "center", "bottom"];
    pub const TEXT_WRAP: &[&str] = &["none", "wrap", "roll", "hover-roll", "hide"];
    /// `YogaOverflow`.
    pub const OVERFLOW: &[&str] = &["visible", "hidden", "scroll"];
    /// `LayoutProperties.DEFAULT_ALIGN_ITEMS`, which is all of them but `baseline`.
    pub const ALIGN_ITEMS: &[&str] = &[
        "auto",
        "start",
        "end",
        "flex-start",
        "flex-end",
        "center",
        "stretch",
    ];
}

const ALIGN_ITEMS: ValueKind = ValueKind::Keyword(<Option<AlignItems>>::NAMES);
const ALIGN_CONTENT: ValueKind = ValueKind::Keyword(<Option<AlignContent>>::NAMES);
const NO_EDGES: Edges<Length> = Edges {
    left: Length::ZERO,
    right: Length::ZERO,
    top: Length::ZERO,
    bottom: Length::ZERO,
};
const NO_SIZE: Size<Length> = Size {
    width: Length::ZERO,
    height: Length::ZERO,
};
const AUTO_LINE: Line<GridPlacement> = Line {
    start: GridPlacement::Auto,
    end: GridPlacement::Auto,
};
/// `ColorPattern.BLUE`.
const BLUE: i32 = 0xff48_52ff_u32 as i32;

/// Declares the built-in properties once, as constant ids and as the entries those ids are of.
macro_rules! builtin_properties {
    ($(
        $(#[$note:meta])*
        $id:ident = $name:literal: $kind:expr, $initial:expr $(, $extra:ident($($arg:expr),*))?;
    )*) => {
        /// Counts the constants.
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        enum Place { $($id),* }

        impl PropertyRegistry {
            $(
                #[doc = concat!("`", $name, "`.")]
                $(#[$note])*
                pub const $id: PropertyId = PropertyId(Place::$id as usize);
            )*
        }

        /// The properties the constants stand for, in their order.
        fn builtins() -> Vec<Property> {
            vec![$({
                // Only around the kind, for `Length` is a kind here and a type after it.
                let kind = {
                    #[allow(unused_imports, reason = "an entry may name a constant")]
                    use ValueKind::*;
                    $kind
                };
                Property::new($name, kind, $initial)$(.$extra($($arg),*))?
            }),*]
        }
    };
}

builtin_properties! {
    // ---- `LayoutProperties`, which `LayoutStyle` takes to be those up to `grid-column` ----
    DISPLAY = "display": Keyword(Display::NAMES), Display::Flex;
    LAYOUT_DIRECTION = "layout-direction": Keyword(LayoutDirection::NAMES), LayoutDirection::Inherit;
    FLEX_BASIS = "flex-basis": Length, Length::Auto;
    FLEX = "flex": OptionalFloat, None::<f32>;
    FLEX_GROW = "flex-grow": OptionalFloat, None::<f32>;
    FLEX_SHRINK = "flex-shrink": OptionalFloat, Some(0.0);
    FLEX_DIRECTION = "flex-direction": Keyword(FlexDirection::NAMES), FlexDirection::Column;
    FLEX_WRAP = "flex-wrap": Keyword(FlexWrap::NAMES), FlexWrap::NoWrap;
    POSITION = "position": Keyword(Position::NAMES), Position::Relative;
    LEFT = "left": Length, Length::Auto;
    TOP = "top": Length, Length::Auto;
    RIGHT = "right": Length, Length::Auto;
    BOTTOM = "bottom": Length, Length::Auto;
    MARGIN_LEFT = "margin-left": Length, Length::Auto;
    MARGIN_TOP = "margin-top": Length, Length::Auto;
    MARGIN_RIGHT = "margin-right": Length, Length::Auto;
    MARGIN_BOTTOM = "margin-bottom": Length, Length::Auto;
    MARGIN_VERTICAL = "margin-vertical": Length, Length::Auto;
    MARGIN_HORIZONTAL = "margin-horizontal": Length, Length::Auto;
    MARGIN_ALL = "margin-all": Length, Length::Auto;
    MARGIN = "margin": LengthRect, NO_EDGES;
    PADDING_LEFT = "padding-left": Length, Length::Auto;
    PADDING_TOP = "padding-top": Length, Length::Auto;
    PADDING_RIGHT = "padding-right": Length, Length::Auto;
    PADDING_BOTTOM = "padding-bottom": Length, Length::Auto;
    PADDING_VERTICAL = "padding-vertical": Length, Length::Auto;
    PADDING_HORIZONTAL = "padding-horizontal": Length, Length::Auto;
    PADDING_ALL = "padding-all": Length, Length::Auto;
    PADDING = "padding": LengthRect, NO_EDGES;
    GAP_ROW = "gap-row": Length, Length::Auto;
    GAP_COLUMN = "gap-column": Length, Length::Auto;
    GAP_ALL = "gap-all": Length, Length::Auto;
    GAP = "gap": DefiniteSize, NO_SIZE;
    WIDTH = "width": Length, Length::Auto;
    HEIGHT = "height": Length, Length::Auto;
    MIN_WIDTH = "min-width": Length, Length::ZERO;
    MIN_HEIGHT = "min-height": Length, Length::ZERO;
    MAX_WIDTH = "max-width": Length, Length::Auto;
    MAX_HEIGHT = "max-height": Length, Length::Auto;
    ASPECT_RATE = "aspect-rate": OptionalFloat, None::<f32>;
    OVERFLOW = "overflow": Keyword(names::OVERFLOW), StyleValue::Keyword("visible"),
        offering(&["visible", "hidden"]);
    ALIGN_ITEMS = "align-items": ALIGN_ITEMS, Some(AlignItems::Stretch), offering(names::ALIGN_ITEMS);
    ALIGN_SELF = "align-self": ALIGN_ITEMS, None::<AlignItems>, offering(names::ALIGN_ITEMS);
    ALIGN_CONTENT = "align-content": ALIGN_CONTENT, Some(AlignContent::FlexStart);
    JUSTIFY_ITEMS = "justify-items": ALIGN_ITEMS, None::<AlignItems>, offering(names::ALIGN_ITEMS);
    JUSTIFY_SELF = "justify-self": ALIGN_ITEMS, None::<AlignItems>, offering(names::ALIGN_ITEMS);
    JUSTIFY_CONTENT = "justify-content": ALIGN_CONTENT, Some(AlignContent::FlexStart);
    GRID_TEMPLATE_ROWS = "grid-template-rows": GridTemplate, GridTemplate::default();
    GRID_TEMPLATE_COLUMNS = "grid-template-columns": GridTemplate, GridTemplate::default();
    GRID_TEMPLATE_AREAS = "grid-template-areas": GridAreas, StyleValue::GridAreas(Vec::new());
    GRID_AUTO_ROWS = "grid-auto-rows": GridAuto, StyleValue::GridAuto(Vec::new());
    GRID_AUTO_COLUMNS = "grid-auto-columns": GridAuto, StyleValue::GridAuto(Vec::new());
    GRID_AUTO_FLOW = "grid-auto-flow": Keyword(GridAutoFlow::NAMES), GridAutoFlow::Row;
    GRID_ROW = "grid-row": GridLine, AUTO_LINE;
    GRID_COLUMN = "grid-column": GridLine, AUTO_LINE;

    // ---- `BasicStyle`, which takes them to be those up to `color` ----
    BACKGROUND = "background": Texture, Texture::default();
    OVERLAY = "overlay": Texture, Texture::default();
    TOOLTIPS = "tooltips": Tooltips, StyleValue::Tooltips(Vec::new());
    Z_INDEX = "z-index": Int, 0;
    TRANSFORM_2D = "transform": Transform, Transform2D::IDENTITY;
    OPACITY = "opacity": Float, 1.0_f32, between(0.0, 1.0);
    OVERFLOW_CLIP = "overflow-clip": Texture, Texture::default();
    TRANSITION = "transition": Transition, Transition::default();
    COLOR = "color": Color, StyleValue::Color(-1);

    // ---- buttons, toggles and switches ----
    BASE_BACKGROUND = "base-background": Texture, Texture::default();
    HOVER_BACKGROUND = "hover-background": Texture, Texture::default();
    PRESSED_BACKGROUND = "pressed-background": Texture, Texture::default();
    UNMARK_BACKGROUND = "unmark-background": Texture, Texture::default();
    MARK_BACKGROUND = "mark-background": Texture, Texture::default();
    COLLAPSE_ICON = "collapse-icon": Texture, Texture::default();
    EXPAND_ICON = "expand-icon": Texture, Texture::default();

    // ---- graph views ----
    ALLOW_ZOOM = "allow-zoom": Bool, true;
    ALLOW_PAN = "allow-pan": Bool, true;
    MIN_SCALE = "min-scale": Float, 0.1_f32, between(0.001, f32::MAX);
    MAX_SCALE = "max-scale": Float, 10.0_f32, between(0.001, f32::MAX);
    GRID_SIZE = "grid-size": Float, 64.0_f32, between(1.0, f32::MAX);
    GRID_MIN_PIXELS = "grid-min-pixels": Float, 14.0_f32, between(1.0, f32::MAX);
    GRID_SUBDIVISIONS = "grid-subdivisions": Int, 4, between(2.0, i32::MAX as f32);
    GRID_LINE_WIDTH = "grid-line-width": Float, 1.0_f32, between(0.0, f32::MAX);
    GRID_LINE_COLOR = "grid-line-color": Color, StyleValue::Color(0x1aff_ffff);
    GRID_ACCENT_COLOR = "grid-accent-color": Color, StyleValue::Color(0x40ff_ffff);
    LOD_ENABLED = "lod-enabled": Bool, true;
    /// In physical screen pixels per UI unit, not canvas zoom, so that a level always means the same
    /// apparent size whatever the GUI scale. 0.65 puts a 9 unit line of text at about 6 pixels, the
    /// point where it stops being readable.
    LOD_SIMPLIFIED_PIXEL_SCALE = "lod-simplified-pixel-scale": Float, 0.65_f32, between(0.0, f32::MAX);
    /// In the same unit. 0.25 puts a 12 unit title bar at about 3 pixels, the point where a node
    /// stops having visible parts.
    LOD_BLOCK_PIXEL_SCALE = "lod-block-pixel-scale": Float, 0.25_f32, between(0.0, f32::MAX);

    // ---- trees ----
    NODE_BACKGROUND = "node-background": Texture, Texture::default();
    NODE_HOVER_BACKGROUND = "node-hover-background": Texture, Texture::fill(BLUE);
    LEAF_BACKGROUND = "leaf-background": Texture, Texture::default();
    LEAF_HOVER_BACKGROUND = "leaf-hover-background": Texture, Texture::fill(BLUE);
    /// Starts as `Icons.RIGHT_ARROW_NO_BAR_S_WHITE`.
    ARROW = "arrow": Texture, right_arrow();

    // ---- progress bars ----
    FILL_DIRECTION = "fill-direction": Keyword(names::FILL_DIRECTION), StyleValue::Keyword("always-full");
    INTERPOLATE = "interpolate": Bool, true;
    INTERPOLATE_STEP = "interpolate-step": Float, 0.1_f32, between(0.0, 1.0);

    // ---- scrollers and sliders ----
    SCROLL_DELTA = "scroll-delta": Float, 0.1_f32, between(0.0, 1.0);
    SCROLL_BAR_SIZE = "scroll-bar-size": Float, 20.0_f32, between(0.0, 100.0);
    SLIDER_STEP = "slider-step": Float, 0.1_f32, between(0.0, 1.0);
    SLIDER_TRACK_SIZE = "slider-track-size": Float, 1.0_f32, between(0.0, f32::MAX);
    SLIDER_HANDLE_SIZE = "slider-handle-size": Float, 3.0_f32, between(1.0, f32::MAX);
    SCROLLER_VIEW_MARGIN = "scroller-view-margin": Float, 5.0_f32;
    SCROLLER_VIEW_MODE = "scroller-view-mode": Keyword(names::SCROLLER_MODE), StyleValue::Keyword("both");
    SCROLLER_VERTICAL_DISPLAY = "scroller-vertical-display":
        Keyword(names::SCROLL_DISPLAY), StyleValue::Keyword("auto");
    SCROLLER_HORIZONTAL_DISPLAY = "scroller-horizontal-display":
        Keyword(names::SCROLL_DISPLAY), StyleValue::Keyword("auto");
    ADAPTIVE_WIDTH = "adaptive-width": Bool, false;
    ADAPTIVE_HEIGHT = "adaptive-height": Bool, false;
    MIN_SCROLL_PIXEL = "min-scroll": Float, 5.0_f32, between(0.0, f32::MAX);
    MAX_SCROLL_PIXEL = "max-scroll": Float, 7.0_f32, between(0.0, f32::MAX);
    VIRTUAL_ITEM_HEIGHT_MODE = "virtual-item-height-mode":
        Keyword(names::ITEM_HEIGHT_MODE), StyleValue::Keyword("variable");
    VIRTUAL_ESTIMATED_ITEM_HEIGHT = "virtual-estimated-item-height":
        Float, 10.0_f32, between(0.001, f32::MAX);
    VIRTUAL_OVERSCAN_PIXELS = "virtual-overscan-pixels": Float, 40.0_f32, between(0.0, f32::MAX);

    // ---- selectors and search ----
    FOCUS_OVERLAY = "focus-overlay": Texture, Texture::default();
    MAX_ITEM = "max-item": Int, 5, between(1.0, i32::MAX as f32);
    VIEW_HEIGHT = "view-height": Float, 50.0_f32, between(1.0, f32::MAX);
    SHOW_OVERLAY = "show-overlay": Bool, true;
    CLOSE_AFTER_SELECT = "close-after-select": Bool, true;

    // ---- slots ----
    HOVER_OVERLAY = "hover-overlay": Texture, Texture::default();
    SLOT_OVERLAY = "slot-overlay": Texture, Texture::default();
    SHOW_SLOT_OVERLAY_ONLY_EMPTY = "show-slot-overlay-only-empty": Bool, true;
    SHOW_FLUID_TOOLTIPS = "show-fluid-tooltips": Bool, true;
    SHOW_ITEM_TOOLTIPS = "show-item-tooltips": Bool, true;
    IS_PLAYER_SLOT = "is-player-slot": Bool, false;
    ACCEPT_QUICK_MOVE = "accept-quick-move": Bool, true;
    QUICK_MOVE_PRIORITY = "quick-move-priority": Int, 0;

    // ---- split windows ----
    PERCENTAGE = "percentage": Float, 50.0_f32, between(0.0, 100.0);
    MIN_PERCENTAGE = "min-percentage": Float, 5.0_f32, between(0.0, 100.0);
    MAX_PERCENTAGE = "max-percentage": Float, 95.0_f32, between(0.0, 100.0);

    // ---- text ----
    FONT_SIZE = "font-size": Float, 9.0_f32, between(0.0, f32::MAX);
    /// Starts as the game's `Style.DEFAULT_FONT`.
    FONT = "font": Identifier, StyleValue::Identifier("minecraft:default".to_owned());
    TEXT_COLOR = "text-color": Color, StyleValue::Color(-1);
    ERROR_COLOR = "error-color": Color, StyleValue::Color(0xffff_0000_u32 as i32);
    CURSOR_COLOR = "cursor-color": Color, StyleValue::Color(0xffee_eeee_u32 as i32);
    TEXT_SHADOW = "text-shadow": Bool, true;
    PLACEHOLDER = "placeholder": Text, "text_field.empty".to_owned();
    LINE_SPACING = "line-spacing": Float, 1.0_f32, between(0.0, f32::MAX);
    ROLL_SPEED = "roll-speed": Float, 1.0_f32, between(0.0, f32::MAX);
    HORIZONTAL_ALIGN = "horizontal-align": Keyword(names::HORIZONTAL), StyleValue::Keyword("left");
    VERTICAL_ALIGN = "vertical-align": Keyword(names::VERTICAL), StyleValue::Keyword("top");
    TEXT_WRAP = "text-wrap": Keyword(names::TEXT_WRAP), StyleValue::Keyword("none");
}

/// `Icons.RIGHT_ARROW_NO_BAR_S_WHITE`.
fn right_arrow() -> Texture {
    Texture::parse("sprite(ldlib2:textures/gui/icon/gdp_icons.png, 188, 240, 5, 5)")
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_builtin_registers_under_its_own_constant() {
        let registry = PropertyRegistry::with_builtins();
        // One refused would have left the constants after it pointing one place too far.
        assert_eq!(registry.all().count(), builtins().len());
        for (id, name) in [
            (PropertyRegistry::DISPLAY, "display"),
            (PropertyRegistry::GRID_COLUMN, "grid-column"),
            (PropertyRegistry::TRANSFORM_2D, "transform"),
            (PropertyRegistry::MIN_SCROLL_PIXEL, "min-scroll"),
            (PropertyRegistry::TEXT_WRAP, "text-wrap"),
        ] {
            assert_eq!(registry.by_name(name), Some(id), "{name}");
            assert_eq!(registry.get(id).map(Property::name), Some(name));
        }
        assert_eq!(registry.by_name("text_wrap"), None);
    }

    #[test]
    fn every_initial_value_survives_being_saved() {
        for (_, property) in PropertyRegistry::with_builtins().all() {
            let saved = property.initial().to_json();
            assert_eq!(
                property.narrow(&saved).as_ref(),
                Some(property.initial()),
                "{}",
                property.name()
            );
        }
    }

    #[test]
    fn a_name_is_taken_once() {
        let mut registry = PropertyRegistry::with_builtins();
        assert_eq!(
            registry.register(Property::new("opacity", ValueKind::Int, 1)),
            None
        );
        let glow = registry.register(Property::new("glow", ValueKind::Int, 1));
        assert_eq!(glow, registry.by_name("glow"));
        assert!(glow > Some(PropertyRegistry::TEXT_WRAP));
        let opacity = registry.get(PropertyRegistry::OPACITY).unwrap();
        assert_eq!(opacity.initial(), &StyleValue::Float(1.0));
    }

    #[test]
    fn an_initial_value_of_another_kind_is_refused() {
        let mut registry = PropertyRegistry::default();
        assert_eq!(
            registry.register(Property::new("glow", ValueKind::Color, 1)),
            None
        );
        assert_eq!(registry.by_name("glow"), None);
    }

    #[test]
    fn ranges_and_candidates_guide_but_do_not_bind() {
        let registry = PropertyRegistry::with_builtins();
        let opacity = registry.get(PropertyRegistry::OPACITY).unwrap();
        assert!(!opacity.range().unwrap().contains(5.0));
        assert_eq!(opacity.parse("5"), Some(StyleValue::Float(5.0)));
        let align = registry.get(PropertyRegistry::ALIGN_ITEMS).unwrap();
        assert!(!align.candidates().contains(&"baseline"));
        assert_eq!(
            align.parse("BASELINE"),
            Some(StyleValue::Keyword("baseline"))
        );
        let wrap = registry.get(PropertyRegistry::TEXT_WRAP).unwrap();
        assert_eq!(wrap.candidates().len(), 5);
        assert_eq!(wrap.config_name(), "property.text-wrap");
    }

    #[test]
    fn only_what_can_be_mixed_transitions() {
        let registry = PropertyRegistry::with_builtins();
        let allows = |id| registry.get(id).unwrap().allows_transition();
        assert!(allows(PropertyRegistry::BACKGROUND) && allows(PropertyRegistry::GAP));
        assert!(!allows(PropertyRegistry::DISPLAY) && !allows(PropertyRegistry::GRID_ROW));
    }

    #[test]
    fn a_property_may_bring_its_own_parser() {
        let mut registry = PropertyRegistry::default();
        let shadow = Property::new(
            "shadow",
            ValueKind::Custom,
            StyleValue::Custom(json!([0, 0])),
        );
        let id = registry.register(shadow.with_parser(|raw| {
            let (x, y) = raw.split_once(' ')?;
            Some(json!([x.parse::<i32>().ok()?, y.parse::<i32>().ok()?]))
        }));
        let shadow = registry.get(id.unwrap()).unwrap();
        assert_eq!(shadow.parse("1 2"), Some(StyleValue::Custom(json!([1, 2]))));
        assert_eq!(shadow.parse("1"), None);
    }
}
