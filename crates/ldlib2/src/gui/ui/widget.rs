//! `gui.ui.UIElement`, `UI`, `ModularUI`, `Style` and `UISubtreeCulling` — the tree of widgets, and
//! what runs it.
//!
//! # What an element is
//!
//! Every one of Java's sixty-seven element classes extends `UIElement`. That class is two things: the
//! state and the tree operations no subclass touches, and a handful of methods subclasses override.
//! Here they are two types:
//!
//! - [`UIElement`] is the first, one struct for every element. It is a handle, like [`StyleBag`]: a
//!   clone is the same element.
//! - [`Widget`] is the second, a trait with a default for everything but the name. An element holds
//!   one, and [`UIElement::widget`] gives it back as the type it is, which is Java's cast.
//!
//! It is not an enum of the sixty-seven because the list is open: Java keeps a registry that mods add
//! elements to, and so does [`ElementRegistry`]. It is not a trait alone because then each element
//! would have to store and forward the tree itself.
//!
//! To port an element class:
//!
//! | In the Java class | Here |
//! |---|---|
//! | its fields | the fields of a struct, in cells where they change, for a [`Widget`] is shared |
//! | its constructor | [`Widget::init`]. The children it adds there become internal parts, and the styles it sets become defaults, as `internalSetup()` had it |
//! | `onAdded`, `onRemoved`, `onLayoutChanged`, `screenTick` | a listener for that [`EventKind`], added in `init`. Nothing else has to be declared for ticking |
//! | `drawContents`, `drawChildren`, `isIntersectWithPoint` | [`Widget::overrides`], for culling reflects on whether they are overridden, and then the renderer or [`Widget::contains_point`] |
//! | its `Style` subclass | [`Widget::style_groups`] |
//! | `serializeNBT`, `loadXml`, `additionalConfigurators` | [`Widget::save`], [`Widget::load_xml`], [`Widget::build_configurator`] |
//!
//! Children are held strongly and parents weakly, as in [`math::Transform`](crate::math::Transform).
//! A listener that needs another element should hold a [`WeakUIElement`]; its own is
//! [`UIEvent::current`].
//!
//! # Events
//!
//! The `event` package has no module of its own, and an element is nothing without it, so [`UIEvent`]
//! is here. An event goes down from the root, through its target, and back up. Which of those it does
//! was set wherever one was made, always the same for one kind, and is in the table of [`EventKind`].
//!
//! `ModularUIWidget` is the input half of [`ModularUI`]. Its methods are called once per thing that
//! happened, with the position in the UI's own space, and first find what is under it. Java reads the
//! element found while the last frame was drawn, and warns that whoever makes up input has to fix that
//! up first. Time and modifier keys are arguments and not asked of the system.
//!
//! # Culling
//!
//! `UISubtreeCulling` lets the walks for drawing, hit testing and ticking pass over a subtree in which
//! nothing would happen. Each element keeps the union of its own box and those in it, and
//! [`ModularUI::draw`] is the walk with the rule applied. Drawing itself is the caller's.
//!
//! - A subtree is skipped when that union is outside the scissor box, and not tested any further when
//!   it is inside. An element that is transformed, or whose [`Overrides`] say it leaves its box, makes
//!   the union say nothing about any element it is in.
//! - Java does not skip under a tint, either. That is about when Minecraft flushes its buffers, and
//!   not about what can be seen.
//! - `Mode.OFF` and `Mode.VERIFY` are gone. They compare the walk with one that skips nothing, which a
//!   test here does.
//!
//! # What was dropped
//!
//! - The menu, with `Player` and `AbstractContainerMenu`. A [menu](crate::gui::holder) has a UI, and the UI
//!   does not know. What it says to the one on the other side is in [`gui::sync`](crate::gui::sync), with
//!   the methods an element has for it. Here is only where that is kept, and when it is told.
//! - `UIDebugger` and `embedIn`, which only the debugger asks about. A host that embeds a UI draws it
//!   with a pose and feeds it positions in its own space, so there is no `getLastDrawPose` either.
//! - `ModularUI.active()`, a global for code without an element at hand. [`UIElement::ui`] is for code
//!   with one.
//! - Whether escape closes the screen, a cursor's carried item, and the font, stack and component of a
//!   tooltip. Those are the game's.
//! - The lookups by id prefix, suffix, substring and regular expression, and by type: a filter over
//!   [`ModularUI::elements`].
//! - The caches of positions, poses, paths and sorted children. The walks hand the position down, and
//!   what is left over is asked rarely.
//! - The padding box: no property sets a border, so it is the box itself.
//! - The editor's name and icon for an element, which are a `Component` and a texture.
//!
//! # Deviations
//!
//! - `stopLaterPropagation`, which dialogs use, is [`UIEvent::stop_immediate_propagation`]. It says that
//!   nothing else gets the event, but Java's dispatcher still calls one listener of each element above.
//! - Adding an element to itself, to something in it, or twice is refused, and not thrown. So is a tree
//!   deeper than [`MAX_DEPTH`], where Java throws a `StackOverflowError` sooner or later.
//! - An element that leaves the UI loses the focus and the hover, without a `blur`. Java goes on
//!   sending it events.
//! - `__hovered__` goes when the pointer leaves the last element. Java leaves it on.
//! - What sticks out of a transformed element that hides its overflow is not hit. Java tests the
//!   pointer before the transform, against a box after it.
//! - [`ModularUI::init`] looks at the root's size after the stylesheets applied, and centres the box
//!   the solver came up with. Java looks before, and centres the size the style asks for.
//! - Loading an element without inline styles clears the ones it has. Java keeps them, so an undo to a
//!   state without any did nothing.
//! - A saved element of an unknown type keeps its id, its styles and its children.
//! - A listener may take apart what it is called about. What it did stands: an element it removed gets
//!   no more events, and is not added, focused or hovered by what was under way.
//! - Only a click starts a double click. In Java letting go anywhere puts off when the last one was.
//! - A `dragEnter` follows every start of a drag. Java forgets to when the last one ended over the same
//!   element.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::iter::successors;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use glam::{Mat4, Vec2, Vec3};
use serde_json::{Value, json};
use taffy::{AvailableSpace, Layout, NodeId};

use super::layout::{self, LayoutTree};
use super::style::engine::{
    BasicStyle, HierarchicalStyleMatcher, LayoutStyle, Style, StyleBag, StyleChange, StyleElement,
    StyleEngine, StyleOrigin, StyleSlot, Stylesheet, StylesheetManager, parse_declarations,
};
use super::style::properties::{PropertyId, PropertyRegistry};
use super::style::values::{Length, StyleValue, Texture, ValueKind};
use crate::configurator::accessors::{CollectionAccessor, IConfiguratorAccessor, ValueAccessor};
use crate::configurator::core::{
    Binding, ConfigNumber, Configurable, ConfigurableHistory, Configurator, ConfiguratorGroup,
    ConfiguratorKind, Editor, IConfigurable, NumberEditor, NumberType, RecordAction,
};
use crate::gui::sync::UISyncManager;
use crate::gui::sync::element::ElementSync;
use crate::math::{Rect, Size};
use crate::syncdata::Subscription;
use crate::utils::animation::AnimationEngine;
use crate::utils::data::CompoundTag;
use crate::utils::xml::Element;

/// How many elements may be inside of each other. Layout, drawing and most else go down the tree by
/// calling themselves, and a file somebody downloaded must not run them out of stack, which cannot be
/// caught. Windows gives a program 1 MiB. That is enough for 256 nested grids, the largest there are,
/// or for 50 without optimisation.
pub const MAX_DEPTH: usize = 128;
/// How often styles and layout may set each other off within one frame, and how often styles may set
/// off styles.
const MAX_PASSES: usize = 10;
/// Within this of the last click on the same element, a click is a double click. HTML5 has the same.
const DOUBLE_CLICK: Duration = Duration::from_millis(300);
/// Covers the rounding between the sums of a subtree's bounds and an element's own position.
const BOUNDS_MARGIN: Vec2 = Vec2::ONE;
/// Past this a pixel is less than a float can tell, and bounds say nothing.
const BOUNDS_LIMIT: f32 = 1e6;

// ---- events ----

/// `UIEvents` — what can happen to an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    /// `MOUSE_DOWN`.
    MouseDown,
    /// `MOUSE_UP`.
    MouseUp,
    /// `CLICK` — down and up on the same element.
    Click,
    /// `DOUBLE_CLICK`, after the second [`EventKind::Click`].
    DoubleClick,
    /// `MOUSE_MOVE`.
    MouseMove,
    /// `MOUSE_ENTER`.
    MouseEnter,
    /// `MOUSE_LEAVE`.
    MouseLeave,
    /// `MOUSE_WHEEL`, by [`UIEvent::delta`].
    MouseWheel,
    /// `DRAG_ENTER` — something dragged came over the element.
    DragEnter,
    /// `DRAG_LEAVE`. [`UIEvent::related`] is what it went over instead, if anything.
    DragLeave,
    /// `DRAG_UPDATE` — it moved over the element.
    DragUpdate,
    /// `DRAG_SOURCE_UPDATE` — it moved, wherever. For the element the drag started at.
    DragSourceUpdate,
    /// `DRAG_PERFORM` — it was dropped on the element.
    DragPerform,
    /// `DRAG_END` — it was dropped, wherever. For the element the drag started at, and
    /// [`UIEvent::related`] is what it was dropped on.
    DragEnd,
    /// `FOCUS`. [`UIEvent::related`] lost it.
    Focus,
    /// `BLUR`. [`UIEvent::related`] gained it.
    Blur,
    /// `FOCUS_IN`, before [`EventKind::Focus`].
    FocusIn,
    /// `FOCUS_OUT`, before [`EventKind::Blur`].
    FocusOut,
    /// `KEY_DOWN`.
    KeyDown,
    /// `KEY_UP`.
    KeyUp,
    /// `CHAR_TYPED`.
    CharTyped,
    /// `HOVER_TOOLTIPS` — asks for [`UIEvent::tooltips`].
    HoverTooltips,
    /// `VALIDATE_COMMAND` — asks who runs [`UIEvent::command`]. Stop the event to answer.
    ValidateCommand,
    /// `EXECUTE_COMMAND`.
    ExecuteCommand,
    /// `LAYOUT_CHANGED` — the element's box did, or how much room what is in it takes.
    LayoutChanged,
    /// `FILE_DROP` — files from outside, in [`UIEvent::dropped_files`].
    FileDrop,
    /// `STYLE_CHANGED`.
    StyleChanged,
    /// `ADDED` — to a parent.
    Added,
    /// `REMOVED` — from its parent, or the UI closed.
    Removed,
    /// `MUI_CHANGED` — the element is in another UI now, or in none.
    UiChanged,
    /// `TICK` — while the element is active and displayed.
    Tick,
}

impl EventKind {
    /// `hasCapturePhase` and `hasBubblePhase`: whether it goes down to its target, and back up.
    fn phases(self) -> (bool, bool) {
        match self {
            Self::MouseDown
            | Self::MouseUp
            | Self::Click
            | Self::DoubleClick
            | Self::MouseMove
            | Self::MouseWheel
            | Self::DragUpdate
            | Self::DragPerform
            | Self::FocusIn
            | Self::FocusOut
            | Self::KeyDown
            | Self::KeyUp
            | Self::FileDrop => (true, true),
            Self::MouseEnter
            | Self::MouseLeave
            | Self::DragEnter
            | Self::DragLeave
            | Self::DragSourceUpdate
            | Self::DragEnd
            | Self::Focus
            | Self::Blur => (true, false),
            Self::ExecuteCommand => (false, true),
            Self::CharTyped
            | Self::HoverTooltips
            | Self::ValidateCommand
            | Self::LayoutChanged
            | Self::StyleChanged
            | Self::Added
            | Self::Removed
            | Self::UiChanged
            | Self::Tick => (false, false),
        }
    }
}

/// `UIEvent.EventPhase`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventPhase {
    /// `CAPTURE` — on its way down.
    Capture,
    /// `AT_TARGET`.
    AtTarget,
    /// `BUBBLE` — on its way back up.
    Bubble,
}

/// The modifier keys held. On macOS the command key is `ctrl`, as `KeyState` has it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// `isShiftDown`.
    pub shift: bool,
    /// `isCtrlDown`.
    pub ctrl: bool,
    /// `isAltDown`.
    pub alt: bool,
}

/// `UIEvent`. What is not about its kind of event is left at zero or `None`.
#[derive(Clone)]
pub struct UIEvent {
    /// `type`.
    pub kind: EventKind,
    /// `target` — what it happened to.
    pub target: UIElement,
    /// `currentElement` — whose listener is being called.
    pub current: UIElement,
    /// `relatedTarget` — the other element, for an event about two.
    pub related: Option<UIElement>,
    /// `phase`.
    pub phase: EventPhase,
    /// `x` and `y`.
    pub position: Vec2,
    /// `deltaX` and `deltaY`: how far the pointer or the wheel moved.
    pub delta: Vec2,
    /// `button`.
    pub button: i32,
    /// `isShiftDown()` and its likes.
    pub modifiers: Modifiers,
    /// `dragHandler` — what is being dragged.
    pub drag: Option<Drag>,
    /// `dragStartX` and `dragStartY` — where the mouse button went down.
    pub drag_start: Vec2,
    /// `keyCode`, as GLFW numbers keys.
    pub key_code: i32,
    /// `scanCode`.
    pub scan_code: i32,
    /// `codePoint`.
    pub character: Option<char>,
    /// `command`, one of the `CommandEvents`: `copy`, `cut`, `paste`, `duplicate`, `select-all`,
    /// `undo`, `redo`, `find`, `save`.
    pub command: Option<String>,
    /// `hoverTooltips`, as translation keys.
    pub tooltips: Option<Vec<String>>,
    /// `droppedFiles`.
    pub dropped_files: Vec<PathBuf>,
    /// `keymapResolved` — set it when a keymap has seen the key. The commands built into
    /// [`ModularUI::key_pressed`] then stay out of it, even for a key the keymap has nothing for:
    /// the user may have taken it away.
    pub is_keymap_resolved: bool,
    is_stopped: bool,
    is_stopped_at_once: bool,
    has_handler: bool,
}

impl UIEvent {
    /// `UIEvent.create`, for `target`. Send it with [`Self::dispatch`].
    pub fn new(kind: EventKind, target: &UIElement) -> Self {
        Self {
            kind,
            target: target.clone(),
            current: target.clone(),
            related: None,
            phase: EventPhase::AtTarget,
            position: Vec2::ZERO,
            delta: Vec2::ZERO,
            button: 0,
            modifiers: Modifiers::default(),
            drag: None,
            drag_start: Vec2::ZERO,
            key_code: 0,
            scan_code: 0,
            character: None,
            command: None,
            tooltips: None,
            dropped_files: Vec::new(),
            is_keymap_resolved: false,
            is_stopped: false,
            is_stopped_at_once: false,
            has_handler: false,
        }
    }

    /// `stopPropagation` — no other element gets this. The rest of this one's listeners do.
    pub fn stop_propagation(&mut self) {
        self.is_stopped = true;
    }

    /// `stopImmediatePropagation` — no other listener gets this.
    pub fn stop_immediate_propagation(&mut self) {
        self.is_stopped = true;
        self.is_stopped_at_once = true;
    }

    /// `stopPropagation` and `hasHandler = false` — no other element gets this, and the game should act on
    /// it as if none had. For a press on an item slot, which the game's own screen handles.
    pub fn leave_to_game(&mut self) {
        self.stop_propagation();
        self.has_handler = false;
    }

    /// `propagationStopped`.
    pub fn is_propagation_stopped(&self) -> bool {
        self.is_stopped
    }

    /// `hasHandler` — whether anything listened.
    pub fn has_handler(&self) -> bool {
        self.has_handler
    }

    /// `UIEventDispatcher.dispatchEvent` — calls the listeners along the way from the root to the
    /// target and back, as far as the kind of event goes.
    pub fn dispatch(&mut self) {
        let path = self.target.path();
        let above = &path[..path.len().saturating_sub(1)];
        let (captures, bubbles) = self.kind.phases();
        if captures {
            self.phase = EventPhase::Capture;
            for element in above {
                self.call(element, true);
                element.tell_server(self, true);
                if self.is_stopped {
                    return;
                }
            }
        }
        self.phase = EventPhase::AtTarget;
        let target = self.target.clone();
        self.call(&target, true);
        self.call(&target, false);
        target.tell_server(self, true);
        target.tell_server(self, false);
        if bubbles {
            self.phase = EventPhase::Bubble;
            for element in above.iter().rev() {
                if self.is_stopped {
                    return;
                }
                self.call(element, false);
                element.tell_server(self, false);
            }
        }
    }

    /// `UIEventDispatcher.dispatchAllChildren` — asks `element` and what is in it, the frontmost first,
    /// until one stops the event. True when one did, and it is [`Self::current`].
    fn dispatch_down(&mut self, element: &UIElement) -> bool {
        self.call(element, true);
        if self.is_stopped {
            return true;
        }
        for child in element.sorted_children() {
            if child.is_active() && child.is_displayed() && self.dispatch_down(&child) {
                return true;
            }
        }
        self.call(element, false);
        self.is_stopped
    }

    fn call(&mut self, element: &UIElement, is_capture: bool) {
        self.current = element.clone();
        for listener in element.listeners(self.kind, is_capture) {
            if self.is_stopped_at_once {
                return;
            }
            self.has_handler = true;
            listener(self);
        }
    }
}

/// `UIEventListener`.
type Handler = Rc<dyn Fn(&mut UIEvent)>;

struct Listener {
    id: u64,
    kind: EventKind,
    is_capture: bool,
    handler: Handler,
}

/// `DragHandler` — something being dragged, from [`UIElement::start_drag`] until the button is let go.
#[derive(Clone)]
pub struct Drag {
    /// `dragSource` — the element it started at.
    pub source: Option<UIElement>,
    /// `draggingObject`. Ask an event for it with [`Self::object`].
    pub payload: Rc<dyn Any>,
    /// `dragTexture`, drawn at the pointer.
    pub texture: Texture,
    /// `offsetX` and `offsetY` of the texture from the pointer.
    pub offset: Vec2,
    /// `width` and `height` of the texture.
    pub size: Vec2,
}

impl Drag {
    /// `startDrag(object, texture)`, with the size a texture has there by default.
    pub fn new(payload: impl Any, texture: Texture) -> Self {
        Self {
            source: None,
            payload: Rc::new(payload),
            texture,
            offset: Vec2::splat(-20.0),
            size: Vec2::splat(40.0),
        }
    }

    /// `setDragTexture`, centred on the pointer as every caller has it.
    pub fn sized(self, size: Vec2) -> Self {
        Self {
            offset: size / -2.0,
            size,
            ..self
        }
    }

    /// `getDraggingObject`, if it is a `T`.
    pub fn object<T: Any>(&self) -> Option<&T> {
        self.payload.downcast_ref()
    }
}

// ---- widgets ----

/// `UISubtreeCulling.overrides` — what a [`Widget`] does that culling could not guess from its box.
/// Java finds out by reflection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    /// `DRAWS_OUTSIDE_BOX` — it may draw where neither its box nor one in it is.
    pub draws_outside_box: bool,
    /// `HITS_OUTSIDE_BOX` — [`Widget::contains_point`] may be true there.
    pub hits_outside_box: bool,
}

/// A `Style` subclass: the name of its group in the inspector, and its `getProperties()`.
pub type StyleGroup = (&'static str, &'static [PropertyId]);

/// What an element class adds to `UIElement`. See the module header for how to port one.
pub trait Widget: Any {
    /// `name` — what it is registered under, and what an element selector matches: `text-field`.
    fn element_name(&self) -> &str;

    /// The constructor. What it adds and sets becomes the element's own.
    fn init(&self, _element: &UIElement) {}

    /// See [`Overrides`].
    fn overrides(&self) -> Overrides {
        Overrides::default()
    }

    /// `isIntersectWithPoint` — whether a point, in the space the element is laid out in, is on it.
    fn contains_point(&self, element: &UIElement, point: Vec2) -> bool {
        is_within(point, element.position(), element.size())
    }

    /// `shouldDrawChildren` — false for one that stands in for what is in it, such as a node zoomed
    /// out too far to read.
    fn draws_children(&self) -> bool {
        true
    }

    /// `ownsKey` — whether the element, while focused, takes this key for itself. A keymap asks before
    /// it runs a shortcut that is a bare key.
    fn owns_key(&self, _event: &UIEvent) -> bool {
        false
    }

    /// `isTextInput` — whether the user can type into it now.
    fn is_text_input(&self) -> bool {
        false
    }

    /// `getContentHost` — the part that children from a file or an editor go into. Overriding
    /// `addEditorChild` was another way to say so, but for a tab view, which makes a page for each: that
    /// is [`Self::load_xml_child`].
    fn content_host(&self, element: &UIElement) -> UIElement {
        element.clone()
    }

    /// Its own `Style` subclasses, for the inspector. The values are in the element's
    /// [`StyleBag`], like all others.
    fn style_groups(&self) -> &'static [StyleGroup] {
        &[]
    }

    /// `additionalConfigurators` and the `@Configurable` fields of the class.
    fn build_configurator(&self, _element: &UIElement, _father: &mut ConfiguratorGroup) {}

    /// `serializeNBT` — its own fields, next to what every element saves.
    fn save(&self) -> CompoundTag {
        CompoundTag::new()
    }

    /// `deserializeNBT`. A field that is not there is back at its default.
    fn load(&self, _element: &UIElement, _saved: &CompoundTag) {}

    /// `loadXml` — its own attributes and text.
    fn load_xml(&self, _element: &UIElement, _xml: &Element) {}

    /// `parseXmlChildElement` — true when it took care of `xml` itself.
    fn load_xml_child(
        &self,
        _element: &UIElement,
        _xml: &Element,
        _loader: &XmlLoader<'_>,
    ) -> bool {
        false
    }
}

/// `new UIElement()` — a box, with whatever is put in it.
pub struct Plain;

impl Widget for Plain {
    fn element_name(&self) -> &str {
        "element"
    }
}

/// `LDLib2Registries.UI_ELEMENTS` — the elements a file can name, and the properties they can have.
pub struct ElementRegistry {
    properties: Rc<PropertyRegistry>,
    factories: BTreeMap<String, Box<dyn Fn() -> Box<dyn Widget>>>,
}

impl ElementRegistry {
    /// A registry that knows only [`Plain`].
    pub fn new(properties: Rc<PropertyRegistry>) -> Self {
        let mut registry = Self {
            properties,
            factories: BTreeMap::new(),
        };
        registry.register(|| Plain);
        registry
    }

    /// `@LDLRegister` — adds a widget under its own name. False when that is taken.
    pub fn register<W: Widget>(&mut self, factory: impl Fn() -> W + 'static) -> bool {
        let name = factory().element_name().to_owned();
        if self.factories.contains_key(&name) {
            return false;
        }
        self.factories.insert(
            name,
            Box::new(move || -> Box<dyn Widget> { Box::new(factory()) }),
        );
        true
    }

    /// The properties elements of this registry have.
    pub fn properties(&self) -> &Rc<PropertyRegistry> {
        &self.properties
    }

    /// The names there are.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.factories.keys().map(String::as_str)
    }

    /// `get(name).value().get()` — a new element of that name.
    pub fn create(&self, name: &str) -> Option<UIElement> {
        let widget = self.factories.get(name)?();
        Some(UIElement::build(&self.properties, widget))
    }

    /// `UIElement.CODEC.parse` — what [`UIElement::encode`] made. An unknown type is a plain element.
    pub fn decode(&self, saved: &Value) -> UIElement {
        let name = saved.get("type").and_then(Value::as_str);
        let element = name
            .and_then(|name| self.create(name))
            .unwrap_or_else(|| UIElement::new(&self.properties, Plain));
        if let Some(Value::Object(data)) = saved.get("data") {
            element.load(data, self);
        }
        element
    }

    /// `UIElement.copy`.
    pub fn copy(&self, element: &UIElement) -> UIElement {
        self.decode(&element.encode())
    }
}

/// Where the elements and the stylesheets an XML file names come from.
pub struct XmlLoader<'a> {
    /// `LDLib2Registries.UI_ELEMENTS`.
    pub elements: &'a ElementRegistry,
    /// `StylesheetManager.INSTANCE`.
    pub sheets: &'a StylesheetManager,
}

impl XmlLoader<'_> {
    /// The element a tag stands for, with everything in it. `None` when nothing is registered as that.
    pub fn element(&self, xml: &Element) -> Option<UIElement> {
        let element = self.elements.create(&xml.name)?;
        element.load_xml(xml, self);
        Some(element)
    }

    /// `<style>` with rules in it, or `<stylesheet location="…"/>`.
    fn stylesheet(&self, xml: &Element) -> Option<Stylesheet> {
        match xml.name.as_str() {
            "style" => {
                let text = Some(xml.text_content()).filter(|text| !text.trim().is_empty())?;
                Some(Stylesheet::parse(self.elements.properties(), &text))
            }
            "stylesheet" => self.sheets.get(xml.attribute("location")?),
            _ => None,
        }
    }
}

// ---- elements ----

/// What culling knows of an element and everything in it, relative to where the element is.
#[derive(Clone, Copy)]
struct Subtree {
    min: Vec2,
    max: Vec2,
    /// Whether nothing in it draws outside of those.
    is_draw_bounded: bool,
    /// Whether nothing in it is hit outside of those.
    is_hit_bounded: bool,
    /// Whether anything in it listens for [`EventKind::Tick`].
    ticks: bool,
}

struct ElementState {
    widget: Box<dyn Widget>,
    name: Rc<str>,
    bag: StyleBag,
    id: RefCell<Rc<str>>,
    /// In the order they were added.
    classes: RefCell<Vec<String>>,
    sheets: RefCell<Vec<Stylesheet>>,
    parent: RefCell<WeakUIElement>,
    children: RefCell<Vec<UIElement>>,
    listeners: RefCell<Vec<Listener>>,
    next_listener: Cell<u64>,
    is_visible: Cell<bool>,
    is_active: Cell<bool>,
    is_focusable: Cell<bool>,
    is_internal: Cell<bool>,
    allows_hit_test: Cell<bool>,
    ui: RefCell<Weak<UiState>>,
    /// `syncValues`, `rpcEvents`, and what is made of the latter.
    sync: ElementSync,
    /// Its place in the [`LayoutTree`] of its UI.
    node: Cell<Option<NodeId>>,
    layout: Cell<Layout>,
    /// `None` when out of date. One that is up to date implies that everything in it is, so that
    /// invalidating can stop at the first that is not.
    subtree: Cell<Option<Subtree>>,
}

/// `UIElement` — an element of a UI. A clone is the same element.
#[derive(Clone)]
pub struct UIElement(Rc<ElementState>);

/// A [`UIElement`] that may be gone, for a listener to hold.
#[derive(Clone, Default)]
pub struct WeakUIElement(Weak<ElementState>);

impl WeakUIElement {
    /// The element, if something still holds it.
    pub fn upgrade(&self) -> Option<UIElement> {
        self.0.upgrade().map(UIElement)
    }
}

impl PartialEq for UIElement {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for UIElement {}

impl Hash for UIElement {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Rc::as_ptr(&self.0).hash(state);
    }
}

impl fmt::Debug for UIElement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{{{}}}", self.0.name, self.id())
    }
}

/// States are classes with this shape, `__hovered__`. The user does not see them and they are not
/// saved.
fn is_state_class(class: &str) -> bool {
    class.starts_with("__") && class.ends_with("__")
}

/// `isMouseOverRect`.
fn is_within(point: Vec2, position: Vec2, size: Vec2) -> bool {
    point.cmpge(position).all() && point.cmplt(position + size).all()
}

impl UIElement {
    /// `new SomeElement()`.
    pub fn new(properties: &Rc<PropertyRegistry>, widget: impl Widget) -> Self {
        Self::build(properties, Box::new(widget))
    }

    fn build(properties: &Rc<PropertyRegistry>, widget: Box<dyn Widget>) -> Self {
        let element = Self(Rc::new(ElementState {
            name: widget.element_name().into(),
            widget,
            bag: StyleBag::new(properties),
            id: RefCell::new("".into()),
            classes: RefCell::default(),
            sheets: RefCell::default(),
            parent: RefCell::default(),
            children: RefCell::default(),
            listeners: RefCell::default(),
            next_listener: Cell::new(0),
            is_visible: Cell::new(true),
            is_active: Cell::new(true),
            is_focusable: Cell::new(false),
            is_internal: Cell::new(false),
            allows_hit_test: Cell::new(true),
            ui: RefCell::default(),
            sync: ElementSync::default(),
            node: Cell::new(None),
            layout: Cell::new(Layout::new()),
            subtree: Cell::new(None),
        }));
        let weak = element.downgrade();
        element.0.bag.add_listener(move |change| {
            if let Some(element) = weak.upgrade() {
                element.on_style_change(change);
            }
        });
        element.0.widget.init(&element);
        // `internalSetup`, which every Java constructor ends with.
        element.0.bag.move_inline_as_default();
        for child in element.children() {
            child.mark_as_internal();
        }
        element
    }

    /// A handle that does not keep the element alive.
    pub fn downgrade(&self) -> WeakUIElement {
        WeakUIElement(Rc::downgrade(&self.0))
    }

    /// The cast to an element class. `None` when it is another.
    pub fn widget<W: Widget>(&self) -> Option<&W> {
        let widget: &dyn Any = &*self.0.widget;
        widget.downcast_ref()
    }

    /// `ownsKey` and the other questions only the [`Widget`] can answer.
    pub fn as_widget(&self) -> &dyn Widget {
        &*self.0.widget
    }

    /// `getElementName`.
    pub fn element_name(&self) -> Rc<str> {
        Rc::clone(&self.0.name)
    }

    /// `getModularUI`.
    pub fn ui(&self) -> Option<ModularUI> {
        self.0.ui.borrow().upgrade().map(ModularUI)
    }

    /// What it has that is synced, for [`gui::sync`](crate::gui::sync::element).
    pub(crate) fn sync(&self) -> &ElementSync {
        &self.0.sync
    }

    // ---- structure ----

    /// `getParent`.
    pub fn parent(&self) -> Option<Self> {
        self.0.parent.borrow().upgrade()
    }

    /// `getSafeChildren` — a copy, so what is done with it may change the tree.
    pub fn children(&self) -> Vec<Self> {
        self.0.children.borrow().clone()
    }

    /// `getSortedChildren` — the frontmost first: by z-index, and the later one of two with the same.
    pub fn sorted_children(&self) -> Vec<Self> {
        let mut children = self.children();
        children.reverse();
        children.sort_by_key(|child| Reverse(child.style().z_index()));
        children
    }

    /// This element, its parent, and so on. `getFirstAncestorOfType` is a `find` over it.
    pub fn ancestors(&self) -> impl Iterator<Item = Self> {
        successors(Some(self.clone()), Self::parent)
    }

    /// `getStructurePath` — from the root to this element.
    pub fn path(&self) -> Vec<Self> {
        let mut path: Vec<_> = self.ancestors().collect();
        path.reverse();
        path
    }

    /// `selfAndAllChildren` — this element and everything in it, in document order.
    pub fn flatten(&self) -> Vec<Self> {
        let mut found = vec![self.clone()];
        for child in self.children() {
            found.extend(child.flatten());
        }
        found
    }

    /// `select` — what a selector matches of this element and what is in it. Nothing for a selector
    /// that is not one.
    pub fn select(&self, selector: &str) -> Vec<Self> {
        let Some(matcher) = HierarchicalStyleMatcher::parse(selector) else {
            return Vec::new();
        };
        let mut found = self.flatten();
        found.retain(|element| matcher.matches(element));
        found
    }

    /// `selectId(id).findFirst()`.
    pub fn find(&self, id: &str) -> Option<Self> {
        self.flatten()
            .into_iter()
            .find(|element| *element.id() == *id)
    }

    /// `isAncestorOf` — whether `other` is this element or somewhere in it.
    pub fn is_ancestor_of(&self, other: &Self) -> bool {
        other.ancestors().any(|element| element == *self)
    }

    /// `getSiblingIndex`.
    pub fn sibling_index(&self) -> Option<usize> {
        let parent = self.parent()?;
        let siblings = parent.0.children.borrow();
        siblings.iter().position(|child| child == self)
    }

    /// How many elements deep it is, itself included.
    fn height(&self) -> usize {
        let children = self.children();
        1 + children.iter().map(Self::height).max().unwrap_or(0)
    }

    /// `addChild`. False, with nothing changed, when it is there already, this is inside of it, or the
    /// tree would be deeper than [`MAX_DEPTH`].
    pub fn add_child(&self, child: &Self) -> bool {
        self.add_child_at(child, usize::MAX)
    }

    /// Whether `child` may be put in here, but for the parent it has.
    fn can_hold(&self, child: &Self) -> bool {
        !child.is_ancestor_of(self) && self.ancestors().count() + child.height() <= MAX_DEPTH
    }

    /// `addChildAt`. Past the end is at the end. An element that has a parent leaves it first, and
    /// takes the animations running in it along. One that is just being removed cannot be added.
    pub fn add_child_at(&self, child: &Self, index: usize) -> bool {
        let parent = child.parent();
        if parent.as_ref() == Some(self) || !self.can_hold(child) {
            return false;
        }
        let left = child.ui();
        // Listeners hear of the removal, and may have moved this one into the child.
        if parent.is_some_and(|parent| !parent.remove_child(child) || !self.can_hold(child)) {
            return false;
        }
        child.0.parent.replace(self.downgrade());
        {
            let mut children = self.0.children.borrow_mut();
            let index = index.min(children.len());
            children.insert(index, child.clone());
        }
        self.invalidate_subtree();
        let entered = self.ui();
        if let (Some(left), Some(entered)) = (left, &entered) {
            left.hand_over_animations(entered, child);
        }
        child.set_ui(entered.as_ref());
        if child.parent().as_ref() == Some(self) {
            child.notify(EventKind::Added);
        }
        true
    }

    /// `removeChild`. False when it is not one.
    pub fn remove_child(&self, child: &Self) -> bool {
        let Some(index) = child.sibling_index() else {
            return false;
        };
        if child.parent().as_ref() != Some(self) {
            return false;
        }
        // Held until the end of the function, for this may be the last to hold it.
        let _removed = self.0.children.borrow_mut().remove(index);
        child.notify(EventKind::Removed);
        child.set_ui(None);
        child.0.parent.take();
        self.invalidate_subtree();
        true
    }

    /// `removeSelf`. False when it has no parent.
    pub fn remove_self(&self) -> bool {
        self.parent()
            .is_some_and(|parent| parent.remove_child(self))
    }

    /// `clearAllChildren`.
    pub fn clear_children(&self) {
        for child in self.children() {
            self.remove_child(&child);
        }
    }

    /// `clearAllExternalChildren` — removes what a user put in, and leaves the parts of the widget.
    pub fn clear_external_children(&self) {
        for child in self.children() {
            if child.is_internal() {
                child.clear_external_children();
            } else {
                self.remove_child(&child);
            }
        }
    }

    /// `reorderChildren` — without taking any out, so that focus and animations stay. False, with
    /// nothing changed, when `order` is not exactly the children there are.
    pub fn reorder_children(&self, order: &[Self]) -> bool {
        let children = self.children();
        let is_permutation =
            order.len() == children.len() && children.iter().all(|child| order.contains(child));
        if !is_permutation {
            return false;
        }
        self.0.children.replace(order.to_vec());
        let nodes: Option<Vec<_>> = order.iter().map(|child| child.0.node.get()).collect();
        if let (Some(ui), Some(node), Some(nodes)) = (self.ui(), self.0.node.get(), nodes) {
            ui.0.tree.borrow_mut().reorder(node, &nodes);
        }
        true
    }

    /// `onAdded` and `onRemoved` — tells what is in it first.
    fn notify(&self, kind: EventKind) {
        for child in self.children() {
            if child.parent().as_ref() == Some(self) {
                child.notify(kind);
            }
        }
        self.emit(kind);
    }

    /// `_setModularUIInternal`.
    fn set_ui(&self, ui: Option<&ModularUI>) {
        if self.ui().as_ref() == ui {
            return;
        }
        let weak = ui.map_or_else(Weak::new, |ui| Rc::downgrade(&ui.0));
        if let Some(previous) = self.0.ui.replace(weak).upgrade() {
            ModularUI(previous).unregister(self);
        }
        // Each of these steps calls listeners, and one may have taken the element elsewhere.
        let is_done = || self.ui().as_ref() != ui;
        if is_done() {
            return;
        }
        if let Some(ui) = ui {
            ui.register(self);
        }
        if is_done() {
            return;
        }
        self.emit(EventKind::UiChanged);
        for child in self.children() {
            if is_done() {
                return;
            }
            if child.parent().as_ref() == Some(self) {
                child.set_ui(ui);
            }
        }
    }

    /// Forgets its box and its place in the solver's tree, and returns the latter.
    fn leave_layout(&self) -> Option<NodeId> {
        self.0.layout.set(Layout::new());
        self.0.subtree.set(None);
        self.0.node.take()
    }

    // ---- identity and state ----

    /// `getId`. Empty when it has none.
    pub fn id(&self) -> Rc<str> {
        Rc::clone(&self.0.id.borrow())
    }

    /// `setId`.
    pub fn set_id(&self, id: &str) -> &Self {
        if *self.id() != *id {
            self.0.id.replace(id.into());
            self.on_identity_changed();
        }
        self
    }

    /// `getClasses`.
    pub fn classes(&self) -> Vec<String> {
        self.0.classes.borrow().clone()
    }

    /// `hasClass`.
    pub fn has_class(&self, class: &str) -> bool {
        self.0.classes.borrow().iter().any(|own| own == class)
    }

    /// `addClass`.
    pub fn add_class(&self, class: &str) -> &Self {
        if !self.has_class(class) {
            self.0.classes.borrow_mut().push(class.to_owned());
            self.on_identity_changed();
        }
        self
    }

    /// `removeClass`.
    pub fn remove_class(&self, class: &str) -> &Self {
        if self.has_class(class) {
            self.0.classes.borrow_mut().retain(|own| own != class);
            self.on_identity_changed();
        }
        self
    }

    /// `setClasses` — replaces what a user gave it. `__disabled__` and other states stay, which in Java
    /// each caller sees to.
    pub fn set_classes(&self, classes: impl IntoIterator<Item = String>) -> &Self {
        let mut next = self.classes();
        next.retain(|class| is_state_class(class));
        for class in classes {
            if !class.is_empty() && !next.contains(&class) {
                next.push(class);
            }
        }
        if self.0.classes.replace(next.clone()) != next {
            self.on_identity_changed();
        }
        self
    }

    /// `onClassIdChanged`.
    fn on_identity_changed(&self) {
        if let Some(ui) = self.ui() {
            ui.0.styles.schedule_reload(self);
        }
    }

    /// `isVisible`. One that is not still takes its place.
    pub fn is_visible(&self) -> bool {
        self.0.is_visible.get()
    }

    /// `setVisible`.
    pub fn set_visible(&self, is_visible: bool) -> &Self {
        self.0.is_visible.set(is_visible);
        self
    }

    /// `isActive` — by its own flag. See [`Self::is_active_in_hierarchy`].
    pub fn is_active(&self) -> bool {
        self.0.is_active.get()
    }

    /// `setActive`. One that is not has the state `:disabled`.
    pub fn set_active(&self, is_active: bool) -> &Self {
        self.0.is_active.set(is_active);
        if is_active {
            self.remove_class("__disabled__")
        } else {
            self.add_class("__disabled__")
        }
    }

    /// `isActiveInHierarchy` — whether it and all it is in are active.
    pub fn is_active_in_hierarchy(&self) -> bool {
        self.ancestors().all(|element| element.is_active())
    }

    /// `isFocusable`.
    pub fn is_focusable(&self) -> bool {
        self.0.is_focusable.get()
    }

    /// `setFocusable`.
    pub fn set_focusable(&self, is_focusable: bool) -> &Self {
        self.0.is_focusable.set(is_focusable);
        self
    }

    /// `setAllowHitTest` — false lets the pointer through to what is behind it. What is in it is still
    /// hit.
    pub fn set_allow_hit_test(&self, allows: bool) -> &Self {
        self.0.allows_hit_test.set(allows);
        self
    }

    /// `isInternalUI` — whether it is part of a widget.
    pub fn is_internal(&self) -> bool {
        self.0.is_internal.get()
    }

    /// `markAsInternal` — makes it and everything in it part of a widget, and its styles defaults.
    pub fn mark_as_internal(&self) {
        if self.0.is_internal.replace(true) {
            return;
        }
        self.0.bag.move_inline_as_default();
        for child in self.children() {
            child.mark_as_internal();
        }
    }

    /// `isDisplayed` — false for `display: none`.
    pub fn is_displayed(&self) -> bool {
        let display = self.0.bag.computed(PropertyRegistry::DISPLAY);
        display != Some(StyleValue::Keyword("none"))
    }

    // ---- style ----

    /// `getStyleBag`.
    pub fn style_bag(&self) -> &StyleBag {
        &self.0.bag
    }

    /// `getStyle` and `style(consumer)`.
    pub fn style(&self) -> BasicStyle {
        BasicStyle::new(self.0.bag.clone())
    }

    /// `getLayout` and `layout(consumer)`. What the solver makes of it is [`Self::computed_layout`].
    pub fn layout(&self) -> LayoutStyle {
        LayoutStyle::new(self.0.bag.clone())
    }

    /// `getLocalStylesheets`.
    pub fn local_stylesheets(&self) -> Vec<Stylesheet> {
        self.0.sheets.borrow().clone()
    }

    /// `addLocalStylesheet` — for this element and everything in it.
    pub fn add_local_stylesheet(&self, sheet: Stylesheet) -> &Self {
        if !self.0.sheets.borrow().contains(&sheet) {
            self.0.sheets.borrow_mut().push(sheet);
            self.on_local_stylesheets_changed();
        }
        self
    }

    /// `removeLocalStylesheet`. False when it was not there.
    pub fn remove_local_stylesheet(&self, sheet: &Stylesheet) -> bool {
        let before = self.0.sheets.borrow().len();
        self.0.sheets.borrow_mut().retain(|own| own != sheet);
        let was_there = self.0.sheets.borrow().len() != before;
        if was_there {
            self.on_local_stylesheets_changed();
        }
        was_there
    }

    fn on_local_stylesheets_changed(&self) {
        if let Some(ui) = self.ui() {
            ui.0.styles.on_local_stylesheets_changed(self);
        }
    }

    fn on_style_change(&self, change: StyleChange<'_>) {
        match change {
            StyleChange::Candidates => self.emit(EventKind::StyleChanged),
            StyleChange::Computed { property, .. } if layout::is_layout_property(property) => {
                if let Some(ui) = self.ui() {
                    ui.0.restyled.borrow_mut().insert(self.clone());
                }
            }
            StyleChange::Computed { property, .. } => {
                if property == PropertyRegistry::TRANSFORM_2D {
                    self.invalidate_subtree();
                }
            }
        }
    }

    // ---- geometry ----

    /// `getTaffyLayout` — what the solver decided: margins and padding resolved, and the box relative to
    /// the parent's. All zero outside a UI.
    pub fn computed_layout(&self) -> Layout {
        self.0.layout.get()
    }

    /// `getLayoutX` and `getLayoutY` — where it is in its parent, and for the root where the UI is.
    pub fn location(&self) -> Vec2 {
        if self.parent().is_some() {
            let location = self.0.layout.get().location;
            return Vec2::new(location.x, location.y);
        }
        self.ui().map_or(Vec2::ZERO, |ui| ui.0.origin.get())
    }

    /// `getPositionX` and `getPositionY` — where it was laid out in the UI, whatever transforms do.
    pub fn position(&self) -> Vec2 {
        self.ancestors().map(|element| element.location()).sum()
    }

    /// `getSizeWidth` and `getSizeHeight`.
    pub fn size(&self) -> Vec2 {
        let size = self.0.layout.get().size;
        Vec2::new(size.width, size.height)
    }

    /// The position and the size, each rounded as `appendExtraAreas` does. Layout is in fractions, and
    /// [`Rect`] is whole.
    pub fn rect(&self) -> Rect {
        let (position, size) = (self.position().round(), self.size().round());
        // The casts stop at the largest number, and past that so does the sum.
        let (left, up) = (position.x as i32, position.y as i32);
        let right = left.saturating_add(size.x as i32);
        Rect::of_absolute(left, up, right, up.saturating_add(size.y as i32))
    }

    /// `getContentX`, `getContentY`, `getContentWidth` and `getContentHeight` — position and size of
    /// what is inside the padding, for an element that is at `position`.
    fn content_box(&self, position: Vec2) -> (Vec2, Vec2) {
        let layout = self.0.layout.get();
        let start = Vec2::new(layout.padding.left, layout.padding.top);
        let end = Vec2::new(layout.padding.right, layout.padding.bottom);
        (position + start, self.size() - start - end)
    }

    /// `getContentX` and `getContentY`.
    pub fn content_position(&self) -> Vec2 {
        self.content_box(self.position()).0
    }

    /// `getContentWidth` and `getContentHeight`.
    pub fn content_size(&self) -> Vec2 {
        self.content_box(Vec2::ZERO).1
    }

    /// `adaptPositionToScreen` — sets `left` and `top` so that it is on the screen. Where it is too
    /// large for that, its start is.
    pub fn adapt_position_to_screen(&self) {
        if let Some(ui) = self.ui() {
            let screen = ui.screen();
            self.move_into(
                Vec2::ZERO,
                Vec2::new(screen.width as f32, screen.height as f32),
            );
        }
    }

    /// `adaptPositionToElement` — the same with the content of another element.
    pub fn adapt_position_to_element(&self, element: &Self) {
        self.move_into(element.content_position(), element.content_size());
    }

    fn move_into(&self, start: Vec2, size: Vec2) {
        let position = self.position();
        let fitting = position.min(start + size - self.size()).max(start);
        let moved = self.location() + fitting - position;
        if fitting.x != position.x {
            self.layout().left(moved.x);
        }
        if fitting.y != position.y {
            self.layout().top(moved.y);
        }
    }

    /// `getLocalToWorldPose` — from where things in this element are laid out to where they are seen.
    pub fn local_to_world(&self) -> Mat4 {
        let mut pose = Mat4::IDENTITY;
        let mut position = Vec2::ZERO;
        for element in self.path() {
            position += element.location();
            pose *= element.transform_at(position);
        }
        pose
    }

    /// The matrix of its `transform` property.
    fn transform_at(&self, position: Vec2) -> Mat4 {
        let transform = self.style().transform();
        if transform.is_identity() {
            return Mat4::IDENTITY;
        }
        transform.matrix(position, self.size())
    }

    /// `getLocalMouse` — a point of the UI in the space this element is laid out in.
    pub fn to_local(&self, point: Vec2) -> Vec2 {
        transform_point(&self.local_to_world().inverse(), point)
    }

    /// `getLocalMouseNormal` — the same for a distance.
    pub fn to_local_distance(&self, distance: Vec2) -> Vec2 {
        self.local_to_world()
            .inverse()
            .transform_vector3(distance.extend(0.0))
            .truncate()
    }

    /// `isMouseOver` — whether a point of the UI is in this element's box, even where something covers
    /// it.
    pub fn is_mouse_over(&self, point: Vec2) -> bool {
        is_within(self.to_local(point), self.position(), self.size())
    }

    // ---- culling ----

    /// `invalidateSubtreeBounds` and `invalidateSubtreeTicks`.
    fn invalidate_subtree(&self) {
        for element in self.ancestors() {
            if element.0.subtree.take().is_none() {
                return;
            }
        }
    }

    /// `ensureSubtreeBounds` and `ensureSubtreeTicks`.
    fn subtree(&self) -> Subtree {
        if let Some(subtree) = self.0.subtree.get() {
            return subtree;
        }
        let overrides = self.0.widget.overrides();
        let is_untransformed = self.style().transform().is_identity();
        let mut subtree = Subtree {
            min: Vec2::ZERO,
            max: self.size(),
            is_draw_bounded: is_untransformed && !overrides.draws_outside_box,
            is_hit_bounded: is_untransformed && !overrides.hits_outside_box,
            ticks: self.has_listener(EventKind::Tick),
        };
        for child in self.children() {
            let (inner, at) = (child.subtree(), child.location());
            subtree.min = subtree.min.min(at + inner.min);
            subtree.max = subtree.max.max(at + inner.max);
            subtree.is_draw_bounded &= inner.is_draw_bounded;
            subtree.is_hit_bounded &= inner.is_hit_bounded;
            subtree.ticks |= inner.ticks;
        }
        self.0.subtree.set(Some(subtree));
        subtree
    }

    /// `isCulled` against `scissor`, for the element and everything in it: `placeSubtree`.
    fn placement(&self, position: Vec2, pose: &Mat4, scissor: Rect) -> Placement {
        let subtree = self.subtree();
        let Some((min, max)) = subtree
            .bounds_at(position)
            .filter(|_| subtree.is_draw_bounded)
        else {
            return Placement::Partly;
        };
        let (min, max) = project(pose, min, max);
        if !is_on_screen(min, max, scissor) {
            return Placement::Outside;
        }
        let is_inside = min.x > scissor.left as f32
            && min.y > scissor.up as f32
            && max.x < scissor.right as f32
            && max.y < scissor.down as f32;
        if is_inside {
            Placement::Inside
        } else {
            Placement::Partly
        }
    }

    /// `drawInBackground`. `is_inside` says that all of it is known to be inside `scissor`.
    fn draw(
        &self,
        origin: Vec2,
        pose: Mat4,
        scissor: Rect,
        is_inside: bool,
        paint: &mut dyn FnMut(DrawPhase, &UIElement, &DrawFrame),
    ) {
        let style = self.style();
        if !self.is_displayed() || !self.is_visible() || style.opacity() <= 0.0 {
            return;
        }
        let position = origin + self.location();
        let is_inside = is_inside
            || match self.placement(position, &pose, scissor) {
                Placement::Outside => return,
                Placement::Inside => true,
                Placement::Partly => false,
            };
        let depth = Mat4::from_translation(Vec3::Z * style.z_index() as f32);
        let frame = DrawFrame {
            position,
            size: self.size(),
            pose: pose * depth * self.transform_at(position),
            scissor,
        };
        let (min, max) = project(&frame.pose, position, position + frame.size);
        // Java has `drawContents` called for what is culled as well, for whoever overrides that.
        let is_seen = is_inside
            || self.0.widget.overrides().draws_outside_box
            || is_on_screen(min, max, scissor);
        if is_seen {
            paint(DrawPhase::Begin, self, &frame);
        }
        // One with a mask clips by that, and the renderer does it.
        let clips = !style.is_overflow_visible() && style.overflow_clip() == Texture::default();
        let inner = if clips {
            let (start, size) = self.content_box(position);
            let (min, max) = project(&frame.pose, start, start + size);
            scissor.intersects(outward(min, max))
        } else {
            scissor
        };
        let has_room = inner.left < inner.right && inner.up < inner.down;
        if has_room && (is_seen || !clips) && self.0.widget.draws_children() {
            for child in self.sorted_children().iter().rev() {
                child.draw(position, frame.pose, inner, is_inside && !clips, paint);
            }
        }
        if is_seen {
            paint(DrawPhase::End, self, &frame);
        }
    }

    /// `hitTest` — what is at `point` in here, and its z-index.
    fn hit_test(&self, origin: Vec2, point: Vec2) -> Option<(Self, i32)> {
        let position = origin + self.location();
        let subtree = self.subtree();
        if subtree.is_hit_bounded
            && let Some((min, max)) = subtree.bounds_at(position)
            && (point.cmplt(min).any() || point.cmpgt(max).any())
        {
            return None;
        }
        let style = self.style();
        if !self.is_displayed() || !self.is_visible() || style.opacity() <= 0.0 {
            return None;
        }
        let point = transform_point(&self.transform_at(position).inverse(), point);
        let (start, size) = self.content_box(position);
        let mut best: Option<(Self, i32)> = None;
        if style.is_overflow_visible() || is_within(point, start, size) {
            for child in self.sorted_children() {
                let hit = child.hit_test(position, point);
                // Only when further to the front, for the first of two with the same z-index is.
                if let Some((_, z)) = &hit
                    && best.as_ref().is_none_or(|(_, front)| front < z)
                {
                    best = hit;
                }
            }
        }
        if best.is_none() && self.0.allows_hit_test.get() {
            let is_hit = self.0.widget.contains_point(self, point);
            best = is_hit.then(|| (self.clone(), 0));
        }
        best.map(|(element, z)| (element, z.saturating_add(style.z_index())))
    }

    /// `screenTick` — what is in it first.
    fn tick(&self) {
        for child in self.children() {
            if child.is_active() && child.is_displayed() && child.subtree().ticks {
                child.tick();
            }
        }
        self.emit(EventKind::Tick);
    }

    // ---- events ----

    /// `addEventListener`. The latest is called first. Unsubscribing removes it, and dropping the
    /// subscription does not.
    pub fn on(&self, kind: EventKind, listener: impl Fn(&mut UIEvent) + 'static) -> Subscription {
        self.listen(kind, false, Rc::new(listener))
    }

    /// `addEventListener(type, listener, true)` — for events on their way down, before the element they
    /// are for has seen them.
    pub fn on_capture(
        &self,
        kind: EventKind,
        listener: impl Fn(&mut UIEvent) + 'static,
    ) -> Subscription {
        self.listen(kind, true, Rc::new(listener))
    }

    fn listen(&self, kind: EventKind, is_capture: bool, handler: Handler) -> Subscription {
        let id = self.0.next_listener.get();
        self.0.next_listener.set(id + 1);
        self.0.listeners.borrow_mut().push(Listener {
            id,
            kind,
            is_capture,
            handler,
        });
        self.invalidate_subtree();
        let element = self.downgrade();
        Subscription::new(move || {
            let Some(element) = element.upgrade() else {
                return;
            };
            let at = {
                let listeners = element.0.listeners.borrow();
                listeners.iter().position(|listener| listener.id == id)
            };
            // Dropped after the borrow, for what it holds may do anything when it goes.
            let _removed = at.map(|at| element.0.listeners.borrow_mut().remove(at));
            element.invalidate_subtree();
        })
    }

    /// `getCaptureListeners` and `getBubbleListeners`.
    fn listeners(&self, kind: EventKind, is_capture: bool) -> Vec<Handler> {
        let listeners = self.0.listeners.borrow();
        let wanted = listeners
            .iter()
            .rev()
            .filter(|listener| (listener.kind, listener.is_capture) == (kind, is_capture));
        wanted
            .map(|listener| Rc::clone(&listener.handler))
            .collect()
    }

    fn has_listener(&self, kind: EventKind) -> bool {
        let listeners = self.0.listeners.borrow();
        listeners.iter().any(|listener| listener.kind == kind)
    }

    /// Sends an event that says no more than that it happened, if anything listens.
    fn emit(&self, kind: EventKind) {
        if self.has_listener(kind) {
            UIEvent::new(kind, self).dispatch();
        }
    }

    /// `stopInteractionEventsPropagation` — keeps the mouse from what this element is in.
    pub fn stop_interaction_events(&self) -> &Self {
        for kind in [
            EventKind::MouseDown,
            EventKind::MouseUp,
            EventKind::Click,
            EventKind::DoubleClick,
            EventKind::MouseMove,
            EventKind::MouseWheel,
            EventKind::DragUpdate,
            EventKind::DragPerform,
        ] {
            self.on(kind, UIEvent::stop_propagation);
        }
        self
    }

    /// `startDrag` — from this element, in place of whatever is being dragged. False outside a UI.
    pub fn start_drag(&self, drag: Drag) -> bool {
        let Some(ui) = self.ui() else {
            return false;
        };
        ui.stop_drag(None);
        if !ui.holds(self) {
            return false;
        }
        ui.0.drag.replace(Some(Drag {
            source: Some(self.clone()),
            ..drag
        }));
        true
    }

    /// `collectHoverTooltips` — from a listener, or else from the style.
    fn hover_tooltips(&self) -> Option<Vec<String>> {
        let mut event = UIEvent::new(EventKind::HoverTooltips, self);
        event.dispatch();
        let from_style = || Some(self.style().tooltips()).filter(|lines| !lines.is_empty());
        event.tooltips.or_else(from_style)
    }

    // ---- focus and hover ----

    /// `focus`.
    pub fn focus(&self) {
        if let Some(ui) = self.ui() {
            ui.request_focus(Some(self));
        }
    }

    /// `blur`. Nothing happens when it is not focused.
    pub fn blur(&self) {
        if let Some(ui) = self.ui().filter(|_| self.is_focused()) {
            ui.request_focus(None);
        }
    }

    /// `isFocused`.
    pub fn is_focused(&self) -> bool {
        self.ui().and_then(|ui| ui.focused()).as_ref() == Some(self)
    }

    /// `isChildFocused` — whether it is, or something in it.
    pub fn is_self_or_child_focused(&self) -> bool {
        let focused = self.ui().and_then(|ui| ui.focused());
        focused.is_some_and(|focused| self.is_ancestor_of(&focused))
    }

    /// `isHover` — whether it is what is under the pointer.
    pub fn is_hovered(&self) -> bool {
        self.ui().and_then(|ui| ui.hovered()).as_ref() == Some(self)
    }

    /// `isSelfOrChildHover`.
    pub fn is_self_or_child_hovered(&self) -> bool {
        let hovered = self.ui().and_then(|ui| ui.hovered());
        hovered.is_some_and(|hovered| self.is_ancestor_of(&hovered))
    }

    /// `setEnforceFocus` — makes it take the focus back when something in it loses it. `on_lost` is
    /// called once the focus is elsewhere, or nowhere and the pointer is not over this.
    pub fn set_enforce_focus(&self, on_lost: impl Fn(&mut UIEvent) + 'static) -> Subscription {
        self.set_focusable(true);
        self.on_capture(EventKind::Blur, move |event| {
            let element = event.current.clone();
            match &event.related {
                Some(gained) if element.is_ancestor_of(gained) => {}
                None if element.is_self_or_child_hovered() => element.focus(),
                _ => on_lost(event),
            }
        })
    }

    // ---- files ----

    /// `UIElement.CODEC.encodeStart` — [`Self::save`] with its type, for [`ElementRegistry::decode`].
    pub fn encode(&self) -> Value {
        json!({ "type": &*self.element_name(), "data": self.save() })
    }

    /// `serializeNBT` — everything but its type.
    pub fn save(&self) -> CompoundTag {
        self.save_parts(true)
    }

    /// `snapshotOwnState` — [`Self::save`] without what a user put in it, for an undo.
    pub fn save_own_state(&self) -> CompoundTag {
        self.save_parts(false)
    }

    fn save_parts(&self, with_children: bool) -> CompoundTag {
        let mut saved = self.0.widget.save();
        let mut put = |name: &str, value: Value| saved.insert(name.to_owned(), value);
        // What is as in a new element is left out.
        if !self.id().is_empty() {
            put("id", json!(&*self.id()));
        }
        if !self.is_visible() {
            put("isVisible", json!(false));
        }
        if !self.is_active() {
            put("isActive", json!(false));
        }
        if self.is_focusable() {
            put("focusable", json!(true));
        }
        let inline = Style::new(self.0.bag.clone()).to_json();
        if !inline.is_empty() {
            put("inline", inline.into());
        }
        let mut classes = self.classes();
        classes.retain(|class| !is_state_class(class));
        if !classes.is_empty() {
            put("classes", classes.into());
        }
        let (mut internal, mut external) = (Vec::new(), Vec::new());
        for (index, child) in self.children().iter().enumerate() {
            let data = child.save_parts(with_children);
            if child.is_internal() {
                internal.push(Value::Object(data));
            } else {
                let name = &*child.element_name();
                external.push(json!({ "index": index, "type": name, "data": data }));
            }
        }
        if !internal.is_empty() {
            put("internal", internal.into());
        }
        if with_children && !external.is_empty() {
            put("children", external.into());
        }
        saved
    }

    /// `deserializeNBT` — makes it what was saved, whatever it was before.
    pub fn load(&self, saved: &CompoundTag, elements: &ElementRegistry) {
        self.clear_external_children();
        self.load_parts(saved, Some(elements));
    }

    /// `restoreOwnState` — takes a [`Self::save_own_state`] and leaves what a user put in alone.
    pub fn load_own_state(&self, saved: &CompoundTag) {
        self.load_parts(saved, None);
    }

    fn load_parts(&self, saved: &CompoundTag, elements: Option<&ElementRegistry>) {
        // NBT has no booleans, so a number that is not zero counts as true.
        let flag = |name: &str| {
            let value = saved.get(name)?;
            value.as_bool().or(value.as_f64().map(|n| n != 0.0))
        };
        let list = |name: &str| {
            let list = saved.get(name).and_then(Value::as_array);
            list.map_or(&[][..], Vec::as_slice)
        };
        self.set_visible(flag("isVisible").unwrap_or(true));
        self.set_active(flag("isActive").unwrap_or(true));
        self.set_focusable(flag("focusable").unwrap_or(false));
        self.set_id(saved.get("id").and_then(Value::as_str).unwrap_or_default());
        self.set_classes(
            list("classes")
                .iter()
                .filter_map(|class| Some(class.as_str()?.to_owned())),
        );
        let inline = saved.get("inline").and_then(Value::as_object);
        let inline = inline.map(|inline| layout::from_java(self.0.bag.registry(), inline));
        Style::new(self.0.bag.clone()).load_json(&inline.unwrap_or_default());
        self.0.widget.load(self, saved);

        let mut parts = self.children();
        parts.retain(Self::is_internal);
        for (part, saved) in parts.iter().zip(list("internal")) {
            if let Value::Object(saved) = saved {
                part.load_parts(saved, elements);
            }
        }
        if let Some(elements) = elements {
            for child in list("children") {
                let index = child.get("index").and_then(Value::as_u64);
                let index = index.and_then(|index| usize::try_from(index).ok());
                self.add_child_at(&elements.decode(child), index.unwrap_or(usize::MAX));
            }
        }
    }

    /// `loadXml` — adds what a tag says to what the element is.
    ///
    /// Every element takes the attributes `id`, `class`, `style`, `visible`, `active` and `focusable`,
    /// and the tags `<style>`, `<stylesheet location=""/>`, `<internal index="">` for one of its parts,
    /// and those of other elements. A tag nobody knows is skipped.
    pub fn load_xml(&self, xml: &Element, loader: &XmlLoader<'_>) {
        if let Some(id) = xml.attribute("id") {
            self.set_id(id);
        }
        if let Some(is_visible) = xml.get_as_boolean("visible") {
            self.set_visible(is_visible);
        }
        if let Some(is_focusable) = xml.get_as_boolean("focusable") {
            self.set_focusable(is_focusable);
        }
        if let Some(is_active) = xml.get_as_boolean("active") {
            self.set_active(is_active);
        }
        if let Some(text) = xml.attribute("style") {
            let registry = self.0.bag.registry();
            for declaration in parse_declarations(registry, text, &mut Vec::new()) {
                if let Some(value) = declaration.value {
                    let slot = StyleSlot::new(StyleOrigin::Inline, value);
                    self.0.bag.put(declaration.property, slot);
                }
            }
        }
        for class in xml
            .attribute("class")
            .unwrap_or_default()
            .split_whitespace()
        {
            self.add_class(class);
        }
        self.0.widget.load_xml(self, xml);

        for tag in xml.elements() {
            match tag.name.as_str() {
                "style" | "stylesheet" => {
                    if let Some(sheet) = loader.stylesheet(tag) {
                        self.add_local_stylesheet(sheet);
                    }
                }
                "internal" => {
                    let parts = self.children().into_iter().filter(Self::is_internal);
                    let index = tag.get_as("index").unwrap_or(0);
                    if let Some(part) = parts.into_iter().nth(index) {
                        part.load_xml(tag, loader);
                    }
                }
                _ if self.0.widget.load_xml_child(self, tag, loader) => {}
                _ => {
                    if let Some(child) = loader.element(tag) {
                        self.0.widget.content_host(self).add_child(&child);
                    }
                }
            }
        }
    }

    /// One of the `@Configurable` flags.
    fn flag_row(
        &self,
        name: &str,
        tips: &[&str],
        default: bool,
        get: fn(&Self) -> bool,
        set: fn(&Self, bool) -> &Self,
    ) -> Configurator {
        let (read, write) = (self.clone(), self.clone());
        let binding = Binding::new(
            move || json!(get(&read)),
            move |value| {
                if let Some(value) = value.as_bool() {
                    set(&write, value);
                }
            },
        );
        let row = ValueAccessor::widget(json!(default), Editor::Toggle);
        Configurator {
            tips: tips.iter().map(|tip| (*tip).to_owned()).collect(),
            ..row.create(name, binding, &Configurable::default())
        }
    }

    fn id_row(&self) -> Configurator {
        let (read, write) = (self.clone(), self.clone());
        let binding = Binding::new(
            move || json!(&*read.id()),
            move |value| {
                write.set_id(value.as_str().unwrap_or_default());
            },
        );
        let row = ValueAccessor::widget(json!(""), Editor::Text);
        row.create("id", binding, &Configurable::default())
    }

    /// The class selector, without the states, which Java shows and does not let anyone remove.
    fn class_row(&self) -> Configurator {
        let (read, write) = (self.clone(), self.clone());
        let binding = Binding::new(
            move || {
                let mut classes = read.classes();
                classes.retain(|class| !is_state_class(class));
                json!(classes)
            },
            move |value| {
                if let Ok(classes) = serde_json::from_value::<Vec<String>>(value) {
                    write.set_classes(classes);
                }
            },
        );
        let row = CollectionAccessor {
            child: Some(Rc::new(ValueAccessor::widget(json!(""), Editor::Text))),
            is_set: false,
        };
        row.create("UIElement.class", binding, &Configurable::default())
    }
}

impl StyleElement for UIElement {
    fn element_name(&self) -> Rc<str> {
        self.element_name()
    }

    fn id(&self) -> Rc<str> {
        self.id()
    }

    fn has_class(&self, class: &str) -> bool {
        self.has_class(class)
    }

    fn is_internal_ui(&self) -> bool {
        self.is_internal()
    }

    fn parent(&self) -> Option<Self> {
        self.parent()
    }

    fn children(&self) -> Vec<Self> {
        self.children()
    }

    fn style_bag(&self) -> StyleBag {
        self.0.bag.clone()
    }

    fn local_stylesheets(&self) -> Vec<Stylesheet> {
        self.local_stylesheets()
    }
}

impl IConfigurable for UIElement {
    fn build_configurator(&self, father: &mut ConfiguratorGroup) {
        father.add(self.id_row());
        father.add(self.flag_row(
            "UIElement.isVisible",
            &["UIElement.isVisible.tips"],
            true,
            Self::is_visible,
            Self::set_visible,
        ));
        father.add(self.flag_row(
            "UIElement.isActive",
            &["UIElement.isActive.tips"],
            true,
            Self::is_active,
            Self::set_active,
        ));
        father.add(self.flag_row(
            "UIElement.focusable",
            &["UIElement.focusable.tips.0", "UIElement.focusable.tips.1"],
            false,
            Self::is_focusable,
            Self::set_focusable,
        ));
        self.0.widget.build_configurator(self, father);
        father.add(self.class_row());
        let style = self.style();
        for (name, properties) in self.0.widget.style_groups() {
            father.add(style_group(name, &style, properties.iter().copied()));
        }
        let basic = style.properties().map(|(id, _)| id);
        father.add(style_group("BasicStyle", &style, basic));
        layout::build_configurator(&self.layout(), father);
    }

    /// Records only the element's own state, so that undoing an edit of a container leaves what is in
    /// it. Records from the same recorder have the same target.
    fn create_history_recorder(&self) -> Option<ConfigurableHistory> {
        let target = Rc::new(RefCell::new(self.clone()));
        Some(Rc::new(move || {
            RecordAction::with(
                &target,
                |element| element.save_own_state().into(),
                |element, saved| match saved {
                    Value::Object(saved) => {
                        element.load_own_state(saved);
                        true
                    }
                    _ => false,
                },
            )
        }))
    }

    fn configurable_name(&self) -> String {
        self.0.name.to_string()
    }
}

// ---- styles in the inspector ----

/// `Style.buildConfigurator` — a group with a row per property.
pub fn style_group(
    name: &str,
    style: &Style,
    properties: impl IntoIterator<Item = PropertyId>,
) -> Configurator {
    let rows = properties.into_iter().filter_map(|id| style_row(style, id));
    let group = ConfiguratorGroup {
        configurators: rows.collect(),
        ..ConfiguratorGroup::default()
    };
    Configurator::new(name, ConfiguratorKind::Group(group))
}

/// `Property.createConfigurator` — a row for the value `style` sets. It is null while that sets none,
/// and setting it to null is the reset button. `None` for an id of another registry.
///
/// Lengths, grids and transforms are edited as LSS text, for which Java has a widget each.
pub fn style_row(style: &Style, id: PropertyId) -> Option<Configurator> {
    let registry = Rc::clone(style.bag().registry());
    let property = registry.get(id)?;
    let number = |kind| {
        let range = property.range();
        let range =
            range.map(|range| ConfigNumber::range(range.min().as_f64(), range.max().as_f64()));
        Editor::Number(NumberEditor::new(kind, range.as_ref()))
    };
    let editor = match property.kind() {
        ValueKind::Bool => Editor::Toggle,
        ValueKind::Int => number(NumberType::Integer),
        ValueKind::Float | ValueKind::OptionalFloat => number(NumberType::Float),
        ValueKind::Double => number(NumberType::Double),
        ValueKind::Color => Editor::Color,
        ValueKind::Identifier => Editor::Id(None),
        ValueKind::Keyword(_) => Editor::Selector {
            candidates: property
                .candidates()
                .iter()
                .map(|name| json!(name))
                .collect(),
            max_items: 5,
        },
        ValueKind::Tooltips => Editor::TextArea,
        ValueKind::Texture => Editor::Texture,
        _ => Editor::Text,
    };
    let default = style.at(StyleOrigin::Default).own(id);
    let default = default.as_ref().unwrap_or(property.initial()).to_json();
    let (read, write) = (style.clone(), style.clone());
    let binding = Binding::new(
        move || read.own(id).map_or(Value::Null, |value| value.to_json()),
        move |value| {
            if value.is_null() {
                write.unset(id);
                return;
            }
            let registry = write.bag().registry();
            let value = registry
                .get(id)
                .and_then(|property| property.narrow(&value));
            if let Some(value) = value {
                write.set(id, value);
            }
        },
    );
    let row = ValueAccessor::widget(default, editor);
    Some(row.create(&property.config_name(), binding, &Configurable::default()))
}

// ---- drawing ----

/// When [`ModularUI::draw`] calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawPhase {
    /// Before what is in the element: draw its background and its own contents. With an opacity below
    /// one, or a mask, open a layer first.
    Begin,
    /// After it: draw the overlay, and close the layer.
    End,
}

/// `GUIContext`, as far as it is about where to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawFrame {
    /// Where the element was laid out.
    pub position: Vec2,
    /// How large it is.
    pub size: Vec2,
    /// `pose` — from there to the screen. Its depth is the z-index.
    pub pose: Mat4,
    /// `scissorStack.top()` — what may be drawn on.
    pub scissor: Rect,
}

/// `SUBTREE_PARTLY`, `SUBTREE_OUTSIDE` and `SUBTREE_INSIDE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Placement {
    /// Or not known.
    Partly,
    Outside,
    Inside,
}

impl Subtree {
    /// The corners when the element is at `position`. `None` when they are too far out to be exact.
    fn bounds_at(&self, position: Vec2) -> Option<(Vec2, Vec2)> {
        let min = position + self.min - BOUNDS_MARGIN;
        let max = position + self.max + BOUNDS_MARGIN;
        let is_near = |corner: Vec2| corner.abs().cmplt(Vec2::splat(BOUNDS_LIMIT)).all();
        (is_near(min) && is_near(max)).then_some((min, max))
    }
}

fn transform_point(pose: &Mat4, point: Vec2) -> Vec2 {
    pose.transform_point3(point.extend(0.0)).truncate()
}

/// The box around a box after `pose`.
pub(super) fn project(pose: &Mat4, min: Vec2, max: Vec2) -> (Vec2, Vec2) {
    let corners = [min, Vec2::new(max.x, min.y), Vec2::new(min.x, max.y), max];
    let corners = corners.map(|corner| transform_point(pose, corner));
    let far = Vec2::INFINITY;
    corners.iter().fold((far, -far), |(min, max), corner| {
        (min.min(*corner), max.max(*corner))
    })
}

/// The pixels a box touches.
pub(super) fn outward(min: Vec2, max: Vec2) -> Rect {
    let (min, max) = (min.floor(), max.ceil());
    Rect::of_absolute(min.x as i32, min.y as i32, max.x as i32, max.y as i32)
}

/// `isInsideTheScissorView`.
fn is_on_screen(min: Vec2, max: Vec2, scissor: Rect) -> bool {
    outward(min, max).is_collide(scissor)
}

// ---- the UI ----

/// `UI.DynamicSizeProvider` — the root's size for a size of the screen.
pub type DynamicSizeProvider = Rc<dyn Fn(Size) -> Size>;

/// `UI` — a root element with its stylesheets, before anything runs it.
#[derive(Clone)]
pub struct UI {
    /// `rootElement`.
    pub root: UIElement,
    /// `stylesheets`.
    pub stylesheets: Vec<Stylesheet>,
    /// `dynamicSize`.
    pub dynamic_size: Option<DynamicSizeProvider>,
}

impl UI {
    /// `UI.of(rootElement, stylesheets)`. For one by name, ask the [`StylesheetManager`].
    pub fn new(root: UIElement, stylesheets: Vec<Stylesheet>) -> Self {
        Self {
            root,
            stylesheets,
            dynamic_size: None,
        }
    }

    /// `UI.of(rootElement, dynamicSize)`.
    pub fn with_dynamic_size(self, size: impl Fn(Size) -> Size + 'static) -> Self {
        Self {
            dynamic_size: Some(Rc::new(size)),
            ..self
        }
    }

    /// `UI.of(xml)` — a document with a `<root>`, and any number of `<style>` and `<stylesheet>`.
    pub fn from_xml(document: &Element, loader: &XmlLoader<'_>) -> Self {
        let root = UIElement::new(loader.elements.properties(), Plain);
        let mut stylesheets = Vec::new();
        for tag in document.elements() {
            if tag.name == "root" {
                root.load_xml(tag, loader);
            }
            stylesheets.extend(loader.stylesheet(tag));
        }
        Self::new(root, stylesheets)
    }
}

/// Where the pointer is and what it did last.
#[derive(Default)]
struct Pointer {
    /// `None` until it is first heard of, so that nothing is hovered before that.
    position: Option<Vec2>,
    /// `lastHoveredElements`, from the root to `lastHoveredElement`.
    hovered: Vec<UIElement>,
    /// `lastMouseDownElement`, until the button is let go.
    pressed: Option<UIElement>,
    pressed_at: Vec2,
    /// `lastMouseMoveElement` — what last got a `mouseEnter`.
    entered: Option<UIElement>,
    /// `lastMouseDragElement` — what last got a `dragEnter`.
    dragged_over: Option<UIElement>,
    /// `lastMouseClickElement`, `lastMouseClickButton` and `lastMouseClickTime`.
    clicked: Option<(UIElement, i32, Instant)>,
}

/// A frame callback.
type FrameCallback = Rc<dyn Fn(Instant)>;

struct UiState {
    root: UIElement,
    dynamic_size: Option<DynamicSizeProvider>,
    styles: StyleEngine<UIElement>,
    animations: AnimationEngine,
    tree: RefCell<LayoutTree>,
    /// Elements whose layout properties changed since the tree was last told.
    restyled: RefCell<HashSet<UIElement>>,
    screen: Cell<Size>,
    /// `leftPos` and `topPos`.
    origin: Cell<Vec2>,
    /// `layoutWidth` and `layoutHeight`.
    available: Cell<taffy::Size<AvailableSpace>>,
    pointer: RefCell<Pointer>,
    modifiers: Cell<Modifiers>,
    focused: RefCell<Option<UIElement>>,
    drag: RefCell<Option<Drag>>,
    frame_callbacks: RefCell<Vec<(u64, FrameCallback)>>,
    next_callback: Cell<u64>,
    ticks: Cell<u64>,
    /// `syncManager`.
    sync: UISyncManager,
}

impl Drop for UiState {
    /// Lets the elements go that something else still holds, so that they can enter another UI.
    fn drop(&mut self) {
        self.sync.forget_slots();
        // Those that moved on have a UI. Of the rest, this one was the last.
        for element in self.root.flatten() {
            if element.ui().is_none() {
                self.styles.on_element_unregister(&element);
                element.leave_layout();
            }
        }
    }
}

/// `ModularUI` — a UI while it runs: its layout, its styles, its animations, and where the pointer and
/// the focus are. A clone is the same UI. Elements hold it weakly.
///
/// Call [`Self::init`] with the size of the screen, then [`Self::frame`] and [`Self::draw`] for every
/// frame, [`Self::tick`] for every tick, and the rest when it happens. A method that takes input is
/// true when an element listened, which is when the game should not act on it.
#[derive(Clone)]
pub struct ModularUI(Rc<UiState>);

impl PartialEq for ModularUI {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl ModularUI {
    /// `ModularUI.of(ui)`, whose animations start to count at `now`.
    pub fn new(ui: UI, now: Instant) -> Self {
        let animations = AnimationEngine::new(now);
        let styles = StyleEngine::new(animations.clone());
        for sheet in ui.stylesheets {
            styles.add_stylesheet(sheet);
        }
        ui.root.add_class("__root__");
        Self(Rc::new(UiState {
            root: ui.root,
            dynamic_size: ui.dynamic_size,
            styles,
            animations,
            tree: RefCell::default(),
            restyled: RefCell::default(),
            screen: Cell::new(Size::ZERO),
            origin: Cell::new(Vec2::ZERO),
            available: Cell::new(taffy::Size {
                width: AvailableSpace::MaxContent,
                height: AvailableSpace::MaxContent,
            }),
            pointer: RefCell::default(),
            modifiers: Cell::default(),
            focused: RefCell::default(),
            drag: RefCell::default(),
            frame_callbacks: RefCell::default(),
            next_callback: Cell::new(0),
            ticks: Cell::new(0),
            sync: UISyncManager::new(),
        }))
    }

    /// `ui.rootElement`.
    pub fn root(&self) -> &UIElement {
        &self.0.root
    }

    /// `getStyleEngine`, for its stylesheets, and to register it with a [`StylesheetManager`].
    pub fn styles(&self) -> &StyleEngine<UIElement> {
        &self.0.styles
    }

    /// `getAnimationEngine`, to start a
    /// [`StyleAnimation`](super::style::animation::StyleAnimation) on.
    pub fn animations(&self) -> &AnimationEngine {
        &self.0.animations
    }

    /// `syncManager` — what there is to say to the UI on the other side. It says nothing until it is
    /// [connected](UISyncManager::connect).
    pub fn sync_manager(&self) -> &UISyncManager {
        &self.0.sync
    }

    /// `getScreenWidth` and `getScreenHeight`.
    pub fn screen(&self) -> Size {
        self.0.screen.get()
    }

    /// `getTickCounter`.
    pub fn ticks(&self) -> u64 {
        self.0.ticks.get()
    }

    /// `getAllElements`, in document order.
    pub fn elements(&self) -> Vec<UIElement> {
        self.0.root.flatten()
    }

    /// `select`.
    pub fn select(&self, selector: &str) -> Vec<UIElement> {
        self.0.root.select(selector)
    }

    /// `getElementById` — the first of that id.
    pub fn find(&self, id: &str) -> Option<UIElement> {
        self.0.root.find(id)
    }

    // ---- elements coming and going ----

    /// Whether `element` is in this UI now.
    fn holds(&self, element: &UIElement) -> bool {
        element.ui().as_ref() == Some(self)
    }

    /// The root, unless it is in another UI or this one is closed.
    fn own_root(&self) -> Option<&UIElement> {
        Some(&self.0.root).filter(|root| self.holds(root))
    }

    fn root_node(&self) -> Option<NodeId> {
        self.own_root()?.0.node.get()
    }

    /// `registerElement`.
    fn register(&self, element: &UIElement) {
        // A parent in another UI, or none, makes it a root here.
        let parent = element
            .parent()
            .filter(|parent| self.holds(parent))
            .and_then(|parent| Some((parent.0.node.get()?, element.sibling_index()?)));
        let node = self.0.tree.borrow_mut().insert(&element.layout(), parent);
        element.0.node.set(node);
        // Before the styles, which call listeners.
        element.0.sync.enter(&self.0.sync);
        self.0.styles.on_element_register(element);
    }

    /// `unregisterElement`.
    fn unregister(&self, element: &UIElement) {
        // First, for the styles call listeners, and the node means nothing in another tree.
        if let Some(node) = element.leave_layout() {
            self.0.tree.borrow_mut().remove(node);
        }
        element.0.sync.leave(&self.0.sync);
        self.0.styles.on_element_unregister(element);
        self.0.restyled.borrow_mut().remove(element);

        let is_it = |other: &Option<UIElement>| other.as_ref() == Some(element);
        let mut pointer = self.0.pointer.borrow_mut();
        let was_hovered = pointer.hovered.contains(element);
        if let Some(at) = pointer.hovered.iter().position(|other| other == element) {
            pointer.hovered.truncate(at);
        }
        let Pointer {
            pressed,
            entered,
            dragged_over,
            ..
        } = &mut *pointer;
        for last in [pressed, entered, dragged_over] {
            if is_it(last) {
                *last = None;
            }
        }
        pointer.clicked.take_if(|(last, _, _)| last == element);
        drop(pointer);
        if let Some(drag) = self.0.drag.borrow_mut().as_mut()
            && is_it(&drag.source)
        {
            drag.source = None;
        }
        let was_focused = is_it(&self.0.focused.borrow());
        if was_focused {
            self.0.focused.take();
        }
        for (was, class) in [(was_hovered, "__hovered__"), (was_focused, "__focused__")] {
            if was {
                element.remove_class(class);
            }
        }
    }

    /// `handOverAnimations`. An engine advances only while its own UI is drawn, so an animation left
    /// behind would never finish.
    fn hand_over_animations(&self, destination: &Self, moved: &UIElement) {
        let bags: Vec<_> = moved
            .flatten()
            .iter()
            .map(|element| element.style_bag().clone())
            .collect();
        self.0
            .animations
            .hand_over(&destination.0.animations, |owner| {
                bags.iter().any(|bag| bag.owns(owner))
            });
    }

    // ---- frames ----

    /// `init` — puts the UI on a screen of that size, for the first time or after it was resized or
    /// [closed](Self::close). The root is in the middle, unless its `position` is `absolute`.
    pub fn init(&self, screen: Size) {
        let root = &self.0.root;
        self.0.screen.set(screen);
        if let Some(dynamic_size) = &self.0.dynamic_size {
            let size = dynamic_size(screen);
            let layout = root.layout();
            layout.width(size.width as f32).height(size.height as f32);
        }
        // Back from wherever it went. What is in an element is in the same UI as the element.
        root.remove_self();
        root.set_ui(Some(self));
        // A percentage is of the screen. Otherwise the root is as large as what is in it wants.
        self.calculate_styles();
        let available = |id, whole: i32| match root.style_bag().get(id) {
            Some(StyleValue::Length(Length::Percent(_))) => AvailableSpace::Definite(whole as f32),
            _ => AvailableSpace::MaxContent,
        };
        self.0.available.set(taffy::Size {
            width: available(PropertyRegistry::WIDTH, screen.width),
            height: available(PropertyRegistry::HEIGHT, screen.height),
        });
        if let Some(node) = self.root_node() {
            self.0.tree.borrow_mut().mark_dirty(node);
        }
        self.settle();
        let is_absolute = root.style_bag().get(PropertyRegistry::POSITION)
            == Some(StyleValue::Keyword("absolute"));
        let screen = Vec2::new(screen.width as f32, screen.height as f32);
        self.0.origin.set(if is_absolute {
            Vec2::ZERO
        } else {
            // On a whole pixel. `Math.round` takes a half up.
            ((screen - root.size()) / 2.0 + 0.5).floor()
        });
    }

    /// `onRemoved` — sends every element a [`EventKind::Removed`] and lets go of them. Another
    /// [`Self::init`] takes them back.
    pub fn close(&self) {
        // The root may have moved into another UI, and lives on there.
        if let Some(root) = self.own_root() {
            root.notify(EventKind::Removed);
        }
        if let Some(root) = self.own_root() {
            root.set_ui(None);
        }
    }

    /// `renderFrame`, up to the drawing: animations, frame callbacks, styles, layout, and what is under
    /// the pointer now. False when styles and layout kept setting each other off, and were left as they
    /// are; Java logs a warning.
    pub fn frame(&self, now: Instant) -> bool {
        self.0.animations.update_frame(now);
        // A copy, for one may add or remove others.
        let callbacks = self.0.frame_callbacks.borrow().clone();
        for (_, callback) in callbacks {
            callback(now);
        }
        let has_settled = self.settle();
        // What is under the pointer may have moved, though the pointer did not.
        let position = self.0.pointer.borrow().position;
        if let Some(position) = position {
            self.hover(position);
        }
        has_settled
    }

    /// `addFrameCallback` — called once per frame before styles and layout, so that what it changes is
    /// in the same frame. It should hold the UI weakly, if at all. Unsubscribing removes it.
    pub fn on_frame(&self, callback: impl Fn(Instant) + 'static) -> Subscription {
        let id = self.0.next_callback.get();
        self.0.next_callback.set(id + 1);
        self.0
            .frame_callbacks
            .borrow_mut()
            .push((id, Rc::new(callback)));
        let ui = Rc::downgrade(&self.0);
        Subscription::new(move || {
            if let Some(ui) = ui.upgrade() {
                let callbacks = ui.frame_callbacks.take();
                let kept = callbacks.into_iter().filter(|(other, _)| *other != id);
                let kept: Vec<_> = kept.collect();
                ui.frame_callbacks.replace(kept);
            }
        })
    }

    fn calculate_styles(&self) {
        for _ in 0..MAX_PASSES {
            if !self.0.styles.requires_calculation() {
                return;
            }
            self.0.styles.calculate_style();
        }
    }

    /// `calculateStyleAndLayout` — until neither has anything to do. [`Self::frame`] does this; it is
    /// for when a position is needed before the next one. False when it gave up.
    pub fn settle(&self) -> bool {
        for _ in 0..MAX_PASSES {
            if !self.is_unsettled() {
                return true;
            }
            self.calculate_styles();
            self.calculate_layout();
        }
        !self.is_unsettled()
    }

    fn is_unsettled(&self) -> bool {
        let is_dirty = |node| self.0.tree.borrow().is_dirty(node);
        self.0.styles.requires_calculation()
            || !self.0.restyled.borrow().is_empty()
            || self.root_node().is_some_and(is_dirty)
    }

    #[allow(clippy::mutable_key_type, reason = "elements are hashed by address")]
    fn calculate_layout(&self) {
        let Some(root) = self.root_node() else {
            return;
        };
        let restyled = self.0.restyled.take();
        let mut tree = self.0.tree.borrow_mut();
        for element in restyled {
            if let Some(node) = element.0.node.get() {
                tree.restyle(node, &element.layout());
            }
        }
        if !tree.is_dirty(root) {
            return;
        }
        tree.compute(root, self.0.available.get());
        let mut changed = self.0.root.flatten();
        changed.retain(|element| {
            let layout = element.0.node.get().map(|node| tree.layout(node));
            layout.is_some_and(|layout| element.0.layout.replace(layout) != layout)
        });
        drop(tree);
        for element in &changed {
            element.invalidate_subtree();
        }
        // Once all of them are where they belong, for a listener may look at any.
        for element in changed {
            element.emit(EventKind::LayoutChanged);
        }
    }

    /// `drawInBackground` and `drawFrame` — calls `paint` for every element that can be seen in
    /// `viewport`, from back to front, before and after what is in it. `pose` is where the UI goes.
    pub fn draw(
        &self,
        pose: Mat4,
        viewport: Rect,
        paint: &mut dyn FnMut(DrawPhase, &UIElement, &DrawFrame),
    ) {
        if let Some(root) = self.own_root() {
            root.draw(Vec2::ZERO, pose, viewport, false, paint);
        }
    }

    /// `tick`, on the client. What is inactive or not displayed is passed over, with everything in it. Then
    /// what changed is sent, for which a mixin into the container screen calls `syncManager.tick()` in Java.
    pub fn tick(&self) {
        self.tick_with(UIElement::tick);
    }

    /// `tickServer` — the same, on the server: for [`UIElement::on_server`], and not for [`UIElement::on`].
    pub fn tick_server(&self) {
        self.tick_with(UIElement::tick_server);
    }

    fn tick_with(&self, tick: impl Fn(&UIElement)) {
        if let Some(root) = self.own_root() {
            tick(root);
        }
        self.0.sync.tick();
        self.0.ticks.set(self.0.ticks.get() + 1);
    }

    /// `getGuiExtraAreas` — the boxes a recipe viewer should keep clear of, without those inside
    /// another.
    pub fn extra_areas(&self) -> Vec<Rect> {
        fn collect(element: &UIElement, areas: &mut Vec<Rect>) {
            if !element.is_displayed() || !element.is_visible() {
                return;
            }
            let own = element.rect();
            if areas.iter().all(|area| area.unions(own) != *area) {
                areas.push(own);
            }
            for child in element.children() {
                collect(&child, areas);
            }
        }
        let mut areas = Vec::new();
        if let Some(root) = self.own_root() {
            collect(root, &mut areas);
        }
        areas
    }

    // ---- focus ----

    /// `getFocusedElement`.
    pub fn focused(&self) -> Option<UIElement> {
        self.0.focused.borrow().clone()
    }

    /// `requestFocus`, and with `None` `clearFocus`. An element of another UI is refused.
    pub fn request_focus(&self, element: Option<&UIElement>) {
        let is_here = |element: &&UIElement| self.holds(element);
        let old = self.focused();
        if old.as_ref() == element || element.is_some_and(|element| !self.holds(element)) {
            return;
        }
        let send = |kind, target: Option<&UIElement>, related: Option<&UIElement>| {
            if let Some(target) = target.filter(is_here) {
                let related = related.cloned();
                UIEvent {
                    related,
                    ..self.event(kind, target)
                }
                .dispatch();
            }
        };
        send(EventKind::FocusOut, old.as_ref(), element);
        send(EventKind::FocusIn, element, old.as_ref());
        // A listener may have given it to another. None is what is left when it removed the old one.
        let now = self.focused();
        if now.is_some() && now != old {
            return;
        }
        let element = element.filter(is_here);
        self.0.focused.replace(element.cloned());
        if let Some(old) = &old {
            old.remove_class("__focused__");
        }
        send(EventKind::Blur, old.as_ref(), element);
        if self.focused().as_ref() == element {
            if let Some(element) = element {
                element.add_class("__focused__");
            }
            send(EventKind::Focus, element, old.as_ref());
        }
    }

    // ---- the pointer ----

    /// `getLastHoveredElement`.
    pub fn hovered(&self) -> Option<UIElement> {
        self.0.pointer.borrow().hovered.last().cloned()
    }

    /// `getLastMouseX` and `getLastMouseY`. Zero until the pointer is first heard of.
    pub fn pointer(&self) -> Vec2 {
        self.0.pointer.borrow().position.unwrap_or_default()
    }

    /// `hitTestAtScreen` — what is at `point`, without moving the pointer there.
    pub fn hit_test(&self, point: Vec2) -> Option<UIElement> {
        let hit = self.own_root()?.hit_test(Vec2::ZERO, point);
        hit.map(|(element, _)| element)
    }

    /// `refreshHoveredElement`.
    fn hover(&self, position: Vec2) -> Option<UIElement> {
        let hit = self.hit_test(position);
        let path = hit.as_ref().map(UIElement::path).unwrap_or_default();
        let before = {
            let mut pointer = self.0.pointer.borrow_mut();
            pointer.position = Some(position);
            std::mem::replace(&mut pointer.hovered, path.clone())
        };
        for left in before.iter().filter(|element| !path.contains(element)) {
            left.remove_class("__hovered__");
        }
        for entered in path.iter().filter(|element| !before.contains(element)) {
            entered.add_class("__hovered__");
        }
        hit
    }

    /// `KeyState` — which modifier keys are held, for events that are not about a key.
    pub fn set_modifiers(&self, modifiers: Modifiers) {
        self.0.modifiers.set(modifiers);
    }

    /// An event with what this knows filled in.
    fn event(&self, kind: EventKind, target: &UIElement) -> UIEvent {
        let pointer = self.0.pointer.borrow();
        UIEvent {
            position: pointer.position.unwrap_or_default(),
            drag_start: pointer.pressed_at,
            modifiers: self.0.modifiers.get(),
            drag: self.0.drag.borrow().clone(),
            ..UIEvent::new(kind, target)
        }
    }

    /// `mouseClicked` — a button went down.
    pub fn mouse_pressed(&self, position: Vec2, button: i32) -> bool {
        let target = self.hover(position);
        {
            let mut pointer = self.0.pointer.borrow_mut();
            pointer.pressed = target.clone();
            pointer.pressed_at = position;
        }
        let Some(target) = target else {
            self.request_focus(None);
            return false;
        };
        if !target.is_focusable() {
            self.request_focus(None);
        }
        let next = target.ancestors().find(UIElement::is_focusable);
        if let Some(next) = next.filter(UIElement::is_active_in_hierarchy) {
            self.request_focus(Some(&next));
        }
        self.send_button(EventKind::MouseDown, &target, button)
    }

    /// Sends an event about a button, if `target` is still there. True when anything listened.
    fn send_button(&self, kind: EventKind, target: &UIElement, button: i32) -> bool {
        if !self.holds(target) {
            return false;
        }
        let mut event = UIEvent {
            button,
            ..self.event(kind, target)
        };
        event.dispatch();
        event.has_handler
    }

    /// `mouseReleased` — a button went up. On the element it went down on that is a click, and a second
    /// one soon after is a double click too.
    pub fn mouse_released(&self, position: Vec2, button: i32, now: Instant) -> bool {
        let target = self.hover(position);
        if self.is_dragging() {
            if let Some(target) = &target {
                self.event(EventKind::DragPerform, target).dispatch();
            }
            let target = target.as_ref().filter(|target| self.holds(target));
            self.stop_drag(target);
        }
        let pressed = self.0.pointer.borrow_mut().pressed.take();
        let Some(target) = target else {
            return false;
        };
        let mut has_handler = self.send_button(EventKind::MouseUp, &target, button);
        if pressed.as_ref() != Some(&target) {
            return has_handler;
        }
        let last = self.0.pointer.borrow_mut().clicked.take();
        has_handler |= self.send_button(EventKind::Click, &target, button);
        let is_double = last.is_some_and(|(element, with, at)| {
            let since = now.saturating_duration_since(at);
            element == target && with == button && since < DOUBLE_CLICK
        });
        if is_double {
            has_handler |= self.send_button(EventKind::DoubleClick, &target, button);
        } else if self.holds(&target) {
            self.0.pointer.borrow_mut().clicked = Some((target, button, now));
        }
        has_handler
    }

    /// `mouseMoved`, and while something is dragged `mouseDragged`. The position may be outside the
    /// window, where a drag goes on: its source still hears of it.
    pub fn mouse_moved(&self, position: Vec2) -> bool {
        let before = self.0.pointer.borrow().position;
        let delta = position - before.unwrap_or(position);
        let current = self.hover(position);
        let mut has_handler = false;
        let mut send = |kind, target: Option<&UIElement>, related: Option<&UIElement>| {
            if let Some(target) = target.filter(|target| self.holds(target)) {
                let mut event = UIEvent {
                    delta,
                    related: related.cloned(),
                    ..self.event(kind, target)
                };
                event.dispatch();
                has_handler |= event.has_handler;
            }
        };
        send(EventKind::MouseMove, current.as_ref(), None);
        // After every event, for a listener may have removed it.
        let current = current.filter(|current| self.holds(current));
        let entered = self.0.pointer.borrow().entered.clone();
        if entered != current {
            self.0.pointer.borrow_mut().entered = current.clone();
            send(EventKind::MouseLeave, entered.as_ref(), None);
            send(EventKind::MouseEnter, current.as_ref(), None);
        }

        let source = self.drag().and_then(|drag| drag.source);
        send(EventKind::DragSourceUpdate, source.as_ref(), None);
        if !self.is_dragging() {
            return has_handler;
        }
        let current = current.filter(|current| self.holds(current));
        let over = self.0.pointer.borrow().dragged_over.clone();
        if over == current {
            send(EventKind::DragUpdate, current.as_ref(), None);
            return has_handler;
        }
        self.0.pointer.borrow_mut().dragged_over = current.clone();
        send(EventKind::DragLeave, over.as_ref(), current.as_ref());
        if self.is_dragging() {
            send(EventKind::DragEnter, current.as_ref(), None);
        }
        has_handler
    }

    /// `mouseScrolled`.
    pub fn mouse_scrolled(&self, position: Vec2, delta: Vec2) -> bool {
        let Some(target) = self.hover(position) else {
            return false;
        };
        let mut event = UIEvent {
            delta,
            ..self.event(EventKind::MouseWheel, &target)
        };
        event.dispatch();
        event.has_handler
    }

    /// `onFilesDrop` — files from outside the game were dropped at `position`. The system does not say
    /// where they are until then.
    pub fn files_dropped(&self, position: Vec2, files: Vec<PathBuf>) -> bool {
        let Some(target) = self.hover(position).filter(|_| !files.is_empty()) else {
            return false;
        };
        let mut event = UIEvent {
            dropped_files: files,
            ..self.event(EventKind::FileDrop, &target)
        };
        event.dispatch();
        event.has_handler
    }

    /// `isDragging`.
    pub fn is_dragging(&self) -> bool {
        self.0.drag.borrow().is_some()
    }

    /// `getDragHandler`, to draw its texture. `None` while nothing is dragged.
    pub fn drag(&self) -> Option<Drag> {
        self.0.drag.borrow().clone()
    }

    /// `stopDrag` — ends the drag, on top of `target` if on anything, and tells its source.
    pub fn stop_drag(&self, target: Option<&UIElement>) {
        let drag = self.0.drag.take();
        self.0.pointer.borrow_mut().dragged_over = None;
        if let Some(source) = drag.as_ref().and_then(|drag| drag.source.clone()) {
            UIEvent {
                drag,
                related: target.cloned(),
                ..self.event(EventKind::DragEnd, &source)
            }
            .dispatch();
        }
    }

    /// `getTooltipTexts` — the tooltips for what is under the pointer, or for the nearest thing around
    /// it that has any. None are shown while something is dragged, nor when a listener answers with no lines.
    pub fn tooltips(&self) -> Option<Vec<String>> {
        if self.is_dragging() {
            return None;
        }
        let hovered = self.hovered()?;
        hovered
            .ancestors()
            .find_map(|element| element.hover_tooltips())
            .filter(|lines| !lines.is_empty())
    }

    // ---- the keyboard ----

    /// `keyPressed`, by the numbers GLFW has for keys. A chord that is a command, like ctrl+C, runs it
    /// unless a listener stopped the event.
    pub fn key_pressed(&self, key_code: i32, scan_code: i32, modifiers: Modifiers) -> bool {
        self.0.modifiers.set(modifiers);
        let mut has_handler = false;
        if let Some(focused) = self.focused() {
            let mut event = UIEvent {
                key_code,
                scan_code,
                ..self.event(EventKind::KeyDown, &focused)
            };
            event.dispatch();
            has_handler = event.has_handler;
            if event.is_stopped || event.is_keymap_resolved {
                return has_handler;
            }
        }
        if let Some(command) = command_of(key_code, modifiers) {
            has_handler |= self.run_command(command, key_code, scan_code).0;
        }
        has_handler
    }

    /// `keyReleased`.
    pub fn key_released(&self, key_code: i32, scan_code: i32, modifiers: Modifiers) -> bool {
        self.0.modifiers.set(modifiers);
        let Some(focused) = self.focused() else {
            return false;
        };
        let mut event = UIEvent {
            key_code,
            scan_code,
            ..self.event(EventKind::KeyUp, &focused)
        };
        event.dispatch();
        event.has_handler
    }

    /// `charTyped`.
    pub fn char_typed(&self, character: char) -> bool {
        let Some(focused) = self.focused() else {
            return false;
        };
        let mut event = UIEvent {
            character: Some(character),
            ..self.event(EventKind::CharTyped, &focused)
        };
        event.dispatch();
        event.has_handler
    }

    /// `dispatchCommand` — runs one of [`UIEvent::command`] as its keys would, for a keymap that has
    /// keys of its own. True when an element took it.
    pub fn dispatch_command(&self, command: &str) -> bool {
        self.run_command(command, 0, 0).1
    }

    /// Whether anything listened, and whether an element took it. With a focus the command goes there
    /// and up. Without one it goes to the first element that says it wants it.
    fn run_command(&self, command: &str, key_code: i32, scan_code: i32) -> (bool, bool) {
        let event = |kind, target: &UIElement| UIEvent {
            command: Some(command.to_owned()),
            key_code,
            scan_code,
            ..self.event(kind, target)
        };
        if let Some(focused) = self.focused() {
            let mut execute = event(EventKind::ExecuteCommand, &focused);
            execute.dispatch();
            return (execute.has_handler, execute.is_stopped);
        }
        let mut validate = event(EventKind::ValidateCommand, &self.0.root);
        if !validate.dispatch_down(&self.0.root) {
            return (validate.has_handler, false);
        }
        event(EventKind::ExecuteCommand, &validate.current).dispatch();
        (true, true)
    }
}

/// `getCommandType` — the command a chord stands for. GLFW numbers letters as ASCII does.
fn command_of(key_code: i32, modifiers: Modifiers) -> Option<&'static str> {
    if !modifiers.ctrl || modifiers.alt {
        return None;
    }
    let key = u8::try_from(key_code).ok()?;
    Some(match (key, modifiers.shift) {
        (b'C', false) => "copy",
        (b'V', false) => "paste",
        (b'X', false) => "cut",
        (b'A', false) => "select-all",
        (b'Z', false) => "undo",
        (b'Z', true) | (b'Y', false) => "redo",
        (b'F', false) => "find",
        (b'S', false) => "save",
        (b'D', false) => "duplicate",
        _ => return None,
    })
}

/// Elements to try things on, for the tests of this package.
#[cfg(test)]
pub(crate) mod fixture {
    use super::*;

    pub struct Kit {
        pub elements: ElementRegistry,
        pub sheets: StylesheetManager,
    }

    impl Kit {
        pub fn new() -> Self {
            let properties = Rc::new(PropertyRegistry::with_builtins());
            Self {
                elements: ElementRegistry::new(properties),
                sheets: StylesheetManager::default(),
            }
        }

        pub fn loader(&self) -> XmlLoader<'_> {
            XmlLoader {
                elements: &self.elements,
                sheets: &self.sheets,
            }
        }

        /// A plain element with inline styles, `width: 10; height: 5`.
        #[track_caller]
        pub fn element(&self, id: &str, style: &str) -> UIElement {
            let element = UIElement::new(self.elements.properties(), Plain);
            element.set_id(id);
            restyle(&element, style);
            element
        }

        #[track_caller]
        pub fn child(&self, parent: &UIElement, id: &str, style: &str) -> UIElement {
            let child = self.element(id, style);
            assert!(parent.add_child(&child));
            child
        }

        /// Runs `root` on a screen of that size.
        pub fn run(&self, root: &UIElement, width: i32, height: i32, lss: &str) -> ModularUI {
            let sheet = Stylesheet::parse(self.elements.properties(), lss);
            assert_eq!(sheet.warnings(), []);
            let ui = ModularUI::new(UI::new(root.clone(), vec![sheet]), Instant::now());
            ui.init(Size::of(width, height));
            ui
        }
    }

    #[track_caller]
    pub fn restyle(element: &UIElement, style: &str) {
        for declaration in style.split(';').filter(|text| !text.trim().is_empty()) {
            let (name, value) = declaration.split_once(':').expect("a declaration");
            let is_set = element.style().lss(name.trim(), value.trim());
            assert!(is_set, "{declaration}");
        }
    }

    /// The rect of each, `id: left up width height`.
    pub fn boxes(elements: &[UIElement]) -> Vec<String> {
        let line = |element: &UIElement| {
            let rect = element.rect();
            let (width, height) = (rect.width(), rect.height());
            format!(
                "{}: {} {} {width} {height}",
                element.id(),
                rect.left,
                rect.up
            )
        };
        elements.iter().map(line).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::{Kit, boxes, restyle};
    use super::*;
    use crate::gui::ui::style::animation::StyleAnimation;
    use crate::math::Eases;
    use crate::utils::Rng;
    use crate::utils::animation::Animation;

    type Log = Rc<RefCell<Vec<String>>>;

    /// Writes `id kind` to the log for each of these events.
    fn record(log: &Log, element: &UIElement, kinds: &[EventKind]) {
        for kind in kinds {
            let log = Rc::clone(log);
            element.on(*kind, move |event| {
                let line = format!("{} {:?}", event.current.id(), event.kind);
                log.borrow_mut().push(line);
            });
        }
    }

    const CTRL: Modifiers = Modifiers {
        shift: false,
        ctrl: true,
        alt: false,
    };

    // ---- layout ----

    #[test]
    fn a_tree_is_laid_out_by_its_styles() {
        let kit = Kit::new();
        let root = kit.element("root", "width: 200; height: 100");
        kit.child(&root, "header", "height: 20");
        let body = kit.child(&root, "body", "flex: 1; padding-all: 5; gap-all: 3");
        kit.child(&body, "half", "width: 50%; height: 10");
        kit.child(&body, "rest", "flex-grow: 1");
        let ui = kit.run(&root, 320, 240, "#rest { margin-left: 7; }");
        assert_eq!(
            boxes(&ui.elements()),
            [
                "root: 60 70 200 100",
                "header: 60 70 200 20",
                "body: 60 90 200 80",
                "half: 65 95 95 10",
                "rest: 72 108 183 57",
            ]
        );
        assert_eq!(body.content_position(), Vec2::new(65.0, 95.0));
        assert_eq!(body.content_size(), Vec2::new(190.0, 70.0));
    }

    #[test]
    fn an_empty_ui_and_an_element_without_styles() {
        let kit = Kit::new();
        let root = kit.element("root", "");
        let ui = kit.run(&root, 320, 240, "");
        assert_eq!(boxes(&ui.elements()), ["root: 160 120 0 0"]);
        assert!(ui.frame(Instant::now()));
        ui.tick();
        assert_eq!(ui.hit_test(Vec2::new(160.0, 120.0)), None);
        assert!(!ui.mouse_pressed(Vec2::new(160.0, 120.0), 0));
        assert_eq!((ui.tooltips(), ui.ticks()), (None, 1));

        // It is as wide as what it is in, and as high as what is in it.
        restyle(&root, "width: 100; height: 50");
        let bare = kit.child(&root, "bare", "");
        ui.init(Size::of(320, 240));
        assert_eq!(boxes(&ui.elements())[1], "bare: 110 95 100 0");
        kit.child(&bare, "", "height: 12");
        ui.settle();
        assert_eq!(boxes(&ui.elements())[1], "bare: 110 95 100 12");
    }

    #[test]
    fn an_element_outside_a_ui_is_nowhere() {
        let kit = Kit::new();
        let element = kit.element("", "width: 10; height: 10");
        assert_eq!(
            (element.position(), element.size()),
            (Vec2::ZERO, Vec2::ZERO)
        );
        assert_eq!(element.computed_layout(), Layout::new());
        element.focus();
        element.adapt_position_to_screen();
        assert!(!element.is_focused() && !element.is_hovered());
        assert!(!element.start_drag(Drag::new((), Texture::default())));
    }

    #[test]
    fn the_root_goes_where_its_size_says() {
        let kit = Kit::new();
        let place = |style: &str, lss: &str| {
            let root = kit.element("root", style);
            kit.child(&root, "", "width: 30; height: 15");
            let ui = kit.run(&root, 100, 51, lss);
            boxes(std::slice::from_ref(ui.root())).remove(0)
        };
        assert_eq!(
            place("", ""),
            "root: 35 18 30 15",
            "as large as what is in it"
        );
        assert_eq!(place("width: 100%; height: 50%", ""), "root: 0 13 100 26");
        assert_eq!(
            place("position: absolute; width: 40", ""),
            "root: 0 0 40 15"
        );
        assert_eq!(
            place("", ".__root__ { width: 100%; height: 100%; }"),
            "root: 0 0 100 51",
            "a stylesheet counts"
        );
        assert_eq!(
            place("width: 100%; max-width: 60", ""),
            "root: 20 18 60 15",
            "by the size it has, and not the one it asked for"
        );
    }

    #[test]
    fn the_root_follows_the_screen() {
        let kit = Kit::new();
        let root = kit.element("root", "");
        let halved = |screen: Size| Size::of(screen.width / 2, screen.height / 2);
        let ui = UI::new(root.clone(), Vec::new()).with_dynamic_size(halved);
        let ui = ModularUI::new(ui, Instant::now());
        ui.init(Size::of(200, 100));
        assert_eq!(boxes(&ui.elements()), ["root: 50 25 100 50"]);
        ui.init(Size::of(400, 300));
        assert_eq!(boxes(&ui.elements()), ["root: 100 75 200 150"]);
        assert_eq!(ui.screen(), Size::of(400, 300));
    }

    #[test]
    fn what_changes_in_a_running_ui_is_laid_out_again() {
        let kit = Kit::new();
        let root = kit.element("root", "width: 100; height: 100; position: absolute");
        let a = kit.child(&root, "a", "height: 10");
        let c = kit.child(&root, "c", "height: 30");
        let ui = kit.run(&root, 100, 100, ".tall { height: 25; }");
        let log = Log::default();
        for element in [&root, &a, &c] {
            record(&log, element, &[EventKind::LayoutChanged]);
        }
        let shown = |expected: &[&str]| {
            assert!(ui.frame(Instant::now()));
            assert_eq!(boxes(&ui.elements())[1..], *expected);
        };

        shown(&["a: 0 0 100 10", "c: 0 10 100 30"]);
        assert_eq!(log.take(), [""; 0], "nothing changed since `init`");

        let b = kit.element("b", "height: 20");
        assert!(root.add_child_at(&b, 1));
        shown(&["a: 0 0 100 10", "b: 0 10 100 20", "c: 0 30 100 30"]);
        assert_eq!(
            log.take(),
            ["root LayoutChanged", "c LayoutChanged"],
            "the root for what is in it"
        );

        // The style of `a` is inline, and a class does not get past that.
        a.add_class("tall");
        shown(&["a: 0 0 100 10", "b: 0 10 100 20", "c: 0 30 100 30"]);
        a.layout().unset(PropertyRegistry::HEIGHT);
        shown(&["a: 0 0 100 25", "b: 0 25 100 20", "c: 0 45 100 30"]);
        assert_eq!(log.take().len(), 3);

        assert!(root.reorder_children(&[c.clone(), a.clone(), b.clone()]));
        shown(&["c: 0 0 100 30", "a: 0 30 100 25", "b: 0 55 100 20"]);

        assert!(a.remove_self());
        shown(&["c: 0 0 100 30", "b: 0 30 100 20"]);
        assert_eq!(a.size(), Vec2::ZERO);

        c.layout().display(taffy::Display::None);
        shown(&["c: 0 0 0 0", "b: 0 0 100 20"]);
        // A change in what is hidden is there when it is shown.
        let inner = kit.child(&c, "inner", "height: 5");
        ui.settle();
        restyle(&inner, "height: 6");
        ui.settle();
        c.layout().display(taffy::Display::Flex);
        shown(&["c: 0 0 100 30", "inner: 0 0 100 6", "b: 0 30 100 20"]);
    }

    #[test]
    fn listeners_that_set_each_other_off_do_not_hang_a_frame() {
        let kit = Kit::new();
        let root = kit.element("root", "width: 10; height: 10");
        let ui = kit.run(&root, 100, 100, "");
        root.on(EventKind::LayoutChanged, |event| {
            let width = event.current.size().x;
            event.current.layout().width(width + 1.0);
        });
        assert!(ui.frame(Instant::now()));
        root.layout().width(20.0);
        assert!(!ui.frame(Instant::now()));
        assert!(root.size().x > 20.0);

        root.on(EventKind::StyleChanged, |event| {
            let z = event.current.style().z_index();
            event.current.style().set_z_index(z + 1);
        });
        assert!(!ui.frame(Instant::now()));
    }

    #[test]
    fn an_element_is_moved_onto_the_screen_from_every_side() {
        let kit = Kit::new();
        let root = kit.element("root", "width: 100%; height: 100%");
        let popup = kit.child(&root, "popup", "position: absolute; width: 20; height: 10");
        let ui = kit.run(&root, 100, 50, "");
        let adapted = |left: f32, top: f32| {
            popup.layout().left(left).top(top);
            ui.settle();
            popup.adapt_position_to_screen();
            ui.settle();
            popup.position()
        };
        assert_eq!(adapted(30.0, 30.0), Vec2::new(30.0, 30.0));
        assert_eq!(adapted(-5.0, 30.0), Vec2::new(0.0, 30.0));
        assert_eq!(adapted(30.0, -5.0), Vec2::new(30.0, 0.0));
        assert_eq!(adapted(95.0, 30.0), Vec2::new(80.0, 30.0));
        assert_eq!(adapted(95.0, 45.0), Vec2::new(80.0, 40.0));

        restyle(&popup, "width: 200");
        assert_eq!(adapted(-30.0, 10.0), Vec2::new(0.0, 10.0), "too wide");

        let frame = kit.child(
            &root,
            "frame",
            "position: absolute; left: 40; top: 10; width: 30; height: 30; padding-all: 2",
        );
        restyle(&popup, "width: 10; left: 0; top: 0");
        ui.settle();
        popup.adapt_position_to_element(&frame);
        ui.settle();
        assert_eq!(popup.position(), Vec2::new(42.0, 12.0));
    }

    // ---- the tree ----

    #[test]
    fn a_file_cannot_nest_elements_until_the_stack_is_full() {
        let kit = Kit::new();
        let (open, close) = ("<element>".repeat(500), "</element>".repeat(500));
        let xml = Element::parse(&format!("<ui><root>{open}{close}</root></ui>"));
        let ui = UI::from_xml(&xml.unwrap(), &kit.loader());
        assert!((2..=MAX_DEPTH).contains(&ui.root.height()));

        let root = kit.element("root", "width: 100%; height: 100%");
        let mut last = root.clone();
        for _ in 1..MAX_DEPTH {
            last = kit.child(&last, "", "flex: 1; padding-all: 1");
        }
        assert_eq!(root.height(), MAX_DEPTH);
        let more = kit.element("", "");
        assert!(!last.add_child(&more) && more.parent().is_none());
        let pair = kit.element("", "");
        pair.add_child(&more);
        assert!(
            !last.parent().unwrap().add_child(&pair),
            "with what is in it"
        );
        // As deep as it gets, everything still works.
        let ui = kit.run(&root, 1000, 1000, "");
        assert_eq!(ui.hit_test(Vec2::splat(500.0)), Some(last));
        let screen = Rect::of_absolute(0, 0, 1000, 1000);
        assert_eq!(drawn(&ui, screen).len(), 2 * MAX_DEPTH);
        ui.tick();
        assert_eq!(kit.elements.copy(&root).height(), MAX_DEPTH);
    }

    #[test]
    fn an_element_is_in_one_place() {
        let kit = Kit::new();
        let root = kit.element("root", "");
        let a = kit.child(&root, "a", "");
        let b = kit.child(&a, "b", "");
        assert!(!root.add_child(&root), "in itself");
        assert!(!b.add_child(&root), "in what is in it");
        assert!(!root.add_child(&a), "twice");
        assert!(!root.remove_child(&b), "not a child");
        assert_eq!(root.flatten(), [root.clone(), a.clone(), b.clone()]);

        assert!(root.add_child_at(&b, 0));
        assert_eq!(root.children(), [b.clone(), a.clone()]);
        assert_eq!((b.sibling_index(), a.children().len()), (Some(0), 0));
        assert_eq!(b.path(), [root.clone(), b.clone()]);
        assert!(root.is_ancestor_of(&b) && root.is_ancestor_of(&root) && !a.is_ancestor_of(&b));

        let not_all: [&[UIElement]; 4] = [
            &[],
            std::slice::from_ref(&a),
            &[a.clone(), a.clone()],
            &[a.clone(), root.clone()],
        ];
        for order in not_all {
            assert!(!root.reorder_children(order));
        }
        assert_eq!(root.children(), [b, a]);
        root.clear_children();
        assert_eq!(root.flatten().len(), 1);
        assert_eq!((root.sibling_index(), root.remove_self()), (None, false));
    }

    #[test]
    fn a_parent_is_not_kept_alive_by_what_is_in_it() {
        let kit = Kit::new();
        let child = kit.element("child", "");
        let parent = {
            let parent = kit.element("parent", "");
            parent.add_child(&child);
            parent.downgrade()
        };
        assert!(parent.upgrade().is_none());
        assert_eq!(child.parent(), None);
    }

    #[test]
    fn elements_are_found_by_selector_and_id() {
        let kit = Kit::new();
        let root = kit.element("root", "");
        let panel = kit.child(&root, "panel", "");
        panel.add_class("wide");
        let inner = kit.child(&panel, "inner", "");
        let ui = kit.run(&root, 10, 10, "");
        assert_eq!(ui.select(".wide > element"), *std::slice::from_ref(&inner));
        assert_eq!(ui.select("element").len(), 3);
        assert_eq!(ui.select("> >"), []);
        assert_eq!(ui.find("inner"), Some(inner.clone()));
        inner.set_id("renamed");
        assert_eq!((ui.find("inner"), panel.find("root")), (None, None));
    }

    #[test]
    fn coming_and_going_is_told_from_the_inside_out() {
        let kit = Kit::new();
        let root = kit.element("root", "");
        let ui = kit.run(&root, 10, 10, "");
        let panel = kit.element("panel", "");
        let inner = kit.child(&panel, "inner", "");
        let log = Log::default();
        let kinds = [EventKind::Added, EventKind::Removed, EventKind::UiChanged];
        record(&log, &panel, &kinds);
        record(&log, &inner, &kinds);

        root.add_child(&panel);
        assert_eq!(
            log.take(),
            [
                "panel UiChanged",
                "inner UiChanged",
                "inner Added",
                "panel Added"
            ]
        );
        assert!(inner.ui() == Some(ui.clone()));
        root.remove_child(&panel);
        assert_eq!(
            log.take(),
            [
                "inner Removed",
                "panel Removed",
                "panel UiChanged",
                "inner UiChanged"
            ]
        );
        assert!(inner.ui().is_none());

        root.add_child(&panel);
        log.take();
        ui.close();
        assert_eq!(log.take()[..2], ["inner Removed", "panel Removed"]);
        assert!(root.ui().is_none());
        ui.init(Size::of(10, 10));
        assert!(inner.ui() == Some(ui));
    }

    #[test]
    fn a_listener_may_move_what_is_being_moved() {
        let kit = Kit::new();
        // `target` goes into the child it is about to get.
        let (old, target) = (kit.element("old", ""), kit.element("target", ""));
        let child = kit.child(&old, "child", "");
        let inner = target.clone();
        child.on(EventKind::Removed, move |event| {
            assert!(event.current.add_child(&inner));
        });
        assert!(!target.add_child(&child));
        assert_eq!(
            (child.parent(), target.parent()),
            (None, Some(child.clone()))
        );

        // Into another parent, while it leaves this one.
        let (root, other) = (kit.element("root", ""), kit.element("other", ""));
        let ui = kit.run(&root, 10, 10, "");
        let moved = kit.child(&root, "moved", "");
        let into = other.clone();
        moved.on(EventKind::Removed, move |event| {
            assert!(!into.add_child(&event.current), "not until it is gone");
        });
        assert!(root.remove_child(&moved));
        assert!(moved.parent().is_none() && moved.ui().is_none() && other.children().is_empty());
        assert!(other.add_child(&moved));

        // Out again, while it comes in.
        for kind in [EventKind::UiChanged, EventKind::StyleChanged] {
            let shy = kit.element("shy", "");
            let part = kit.child(&shy, "part", "");
            restyle(&part, "width: 1");
            shy.on(kind, |event| {
                event.current.remove_self();
            });
            shy.add_local_stylesheet(Stylesheet::parse(
                kit.elements.properties(),
                "element { height: 1; }",
            ));
            root.add_child(&shy);
            assert!(shy.ui().is_none() && part.ui().is_none(), "{kind:?}");
            part.set_focusable(true).focus();
            assert_eq!((ui.focused(), ui.elements().len()), (None, 1));
            assert!(ui.settle());
        }
    }

    #[test]
    fn a_root_that_moved_on_is_left_alone() {
        let kit = Kit::new();
        let moved = kit.element("moved", "width: 50; height: 50");
        let first = kit.run(&moved, 100, 100, "");
        let root = kit.element("root", "width: 100%; height: 100%");
        // More nodes than the first ever had.
        for _ in 0..9 {
            kit.child(&root, "", "");
        }
        let second = kit.run(&root, 100, 100, "");
        assert!(root.add_child(&moved));
        second.settle();
        first.mouse_moved(Vec2::splat(5.0));
        assert!(first.frame(Instant::now()));
        assert_eq!((first.hovered(), first.extra_areas()), (None, vec![]));
        assert_eq!(drawn(&first, VIEW).len(), 0);
        first.close();
        assert!(moved.ui() == Some(second.clone()));

        first.init(Size::of(100, 100));
        assert!(moved.ui() == Some(first.clone()) && moved.parent().is_none());
        assert_eq!(boxes(&[moved]), ["moved: 25 25 50 50"]);
        assert_eq!(second.elements().len(), 10);
        assert!(second.frame(Instant::now()));
    }

    #[test]
    fn an_element_as_large_as_numbers_go_does_not_overflow() {
        let kit = Kit::new();
        let root = kit.element("root", "width: 100; height: 100");
        let huge = "position: absolute; width: 3e9; height: 3e9; overflow: hidden;";
        for side in [
            "left: 20; top: 20",
            "left: -9e9; top: -9e9",
            "left: 9e9; top: 9e9",
        ] {
            let list = kit.child(&root, "", &format!("{huge} {side}"));
            kit.child(&list, "", "width: 5; height: 5");
        }
        let ui = kit.run(&root, 200, 200, "");
        assert_eq!(ui.extra_areas()[1].right, i32::MAX);
        drawn(&ui, Rect::of_absolute(10, 10, 90, 90));
        ui.hit_test(Vec2::splat(75.0));
    }

    #[test]
    fn an_animation_goes_along_to_another_ui() {
        let kit = Kit::new();
        let start = Instant::now();
        let run = |id: &str| {
            let root = kit.element(id, "width: 100; height: 100");
            let ui = ModularUI::new(UI::new(root, Vec::new()), start);
            ui.init(Size::of(100, 100));
            ui
        };
        let (from, to) = (run("from"), run("to"));
        let moved = kit.child(from.root(), "moved", "width: 0; height: 10");
        let at = |seconds: f32| start + Duration::from_secs_f32(seconds);
        from.frame(at(0.0));
        let timing = Animation {
            duration: 1.0,
            delay: 0.0,
            ease: Eases::LINEAR,
        };
        StyleAnimation::new(timing)
            .target(moved.style_bag())
            .to(PropertyRegistry::WIDTH, Length::Px(80.0))
            .start(from.animations());
        from.frame(at(0.0));
        from.frame(at(0.25));
        assert_eq!(moved.size().x, 20.0);

        assert!(to.root().add_child(&moved));
        from.frame(at(0.5));
        assert_eq!(moved.size().x, 0.0, "not laid out in the other one yet");
        to.frame(at(0.5));
        assert_eq!(moved.size().x, 40.0);
        to.frame(at(2.0));
        assert_eq!(moved.size().x, 80.0);
    }

    #[test]
    fn a_dropped_ui_lets_go_of_its_elements() {
        let kit = Kit::new();
        let root = kit.element("root", "");
        let child = kit.child(&root, "child", "height: 5");
        let ui = kit.run(&root, 50, 50, "#child { width: 20; }");
        assert_eq!(child.size(), Vec2::new(20.0, 5.0));
        drop(ui);
        assert!(root.ui().is_none());
        assert_eq!(child.size(), Vec2::ZERO);
        // Without what the old sheet gave it.
        let ui = kit.run(&root, 50, 50, "element { min-width: 8; }");
        assert_eq!(child.size(), Vec2::new(8.0, 5.0));
        assert!(root.ui() == Some(ui));
    }

    // ---- events ----

    #[test]
    fn an_event_goes_down_to_its_target_and_back() {
        let kit = Kit::new();
        let root = kit.element("root", "");
        let panel = kit.child(&root, "panel", "");
        let button = kit.child(&panel, "button", "");
        let log = Log::default();
        for element in [&root, &panel, &button] {
            for name in ["first", "second"] {
                let (down, up) = (Rc::clone(&log), Rc::clone(&log));
                let write = |log: &Log, event: &UIEvent, name| {
                    let line = format!("{name} {} {:?}", event.current.id(), event.phase);
                    log.borrow_mut().push(line);
                };
                element.on_capture(EventKind::Click, move |event| write(&down, event, name));
                element.on(EventKind::Click, move |event| write(&up, event, name));
            }
        }
        let send = || {
            let mut event = UIEvent::new(EventKind::Click, &button);
            event.dispatch();
            assert!(event.has_handler());
            log.take()
        };
        assert_eq!(
            send(),
            [
                "second root Capture",
                "first root Capture",
                "second panel Capture",
                "first panel Capture",
                "second button AtTarget",
                "first button AtTarget",
                "second button AtTarget",
                "first button AtTarget",
                "second panel Bubble",
                "first panel Bubble",
                "second root Bubble",
                "first root Bubble",
            ]
        );

        let mut stop = panel.on(EventKind::Click, UIEvent::stop_propagation);
        assert_eq!(send().last().unwrap(), "first panel Bubble");
        stop.unsubscribe();
        panel.on(EventKind::Click, UIEvent::stop_immediate_propagation);
        assert_eq!(send().last().unwrap(), "first button AtTarget");
        root.on_capture(EventKind::Click, UIEvent::stop_propagation);
        assert_eq!(send(), ["second root Capture", "first root Capture"]);
    }

    #[test]
    fn a_listener_may_change_what_it_listens_to() {
        let kit = Kit::new();
        let root = kit.element("root", "");
        let child = kit.child(&root, "child", "");
        let count = Rc::new(Cell::new(0));
        let own = Rc::new(RefCell::new(Subscription::noop()));
        let (handle, counted) = (Rc::clone(&own), Rc::clone(&count));
        *own.borrow_mut() = child.on(EventKind::Click, move |event| {
            counted.set(counted.get() + 1);
            handle.borrow_mut().unsubscribe();
            event.current.remove_self();
            event.current.on(EventKind::Click, |_| {});
        });
        let mut event = UIEvent::new(EventKind::Click, &child);
        event.dispatch();
        event.dispatch();
        assert_eq!((count.get(), child.parent()), (1, None));
    }

    /// Two boxes of 20 by 20 side by side in one of 100 by 50, on a screen of the same size.
    fn two_boxes(kit: &Kit) -> (ModularUI, UIElement, UIElement) {
        let root = kit.element("root", "width: 100; height: 50; flex-direction: row");
        let a = kit.child(&root, "a", "width: 20; height: 20");
        let b = kit.child(&root, "b", "width: 20; height: 20");
        let ui = kit.run(&root, 100, 50, ".hot:hover { opacity: 0.5; }");
        (ui, a, b)
    }

    const ON_A: Vec2 = Vec2::new(10.0, 10.0);
    const ON_B: Vec2 = Vec2::new(30.0, 10.0);
    const ON_ROOT: Vec2 = Vec2::new(70.0, 40.0);
    const OUTSIDE: Vec2 = Vec2::new(-300.0, 9000.0);

    #[test]
    fn a_click_is_down_and_up_on_the_same_element() {
        let kit = Kit::new();
        let (ui, a, b) = two_boxes(&kit);
        let log = Log::default();
        let kinds = [
            EventKind::MouseDown,
            EventKind::MouseUp,
            EventKind::Click,
            EventKind::DoubleClick,
        ];
        record(&log, &a, &kinds);
        record(&log, &b, &kinds);
        let start = Instant::now();
        let click = |at: u64, down: Vec2, up: Vec2, button: i32| {
            ui.mouse_pressed(down, button);
            ui.mouse_released(up, button, start + Duration::from_millis(at));
            let mut events = log.take();
            events.retain(|line| !line.contains("Mouse"));
            events
        };
        assert_eq!(click(0, ON_A, ON_A, 0), ["a Click"]);
        assert_eq!(click(299, ON_A, ON_A, 0), ["a Click", "a DoubleClick"]);
        assert_eq!(click(300, ON_A, ON_A, 0), ["a Click"], "not a third");
        assert_eq!(click(600, ON_A, ON_A, 0), ["a Click"], "too late");
        assert_eq!(click(610, ON_A, ON_A, 1), ["a Click"], "another button");
        assert_eq!(click(620, ON_B, ON_B, 1), ["b Click"], "another element");
        assert_eq!(click(630, ON_A, ON_B, 0), [""; 0]);
        assert_eq!(click(640, ON_A, OUTSIDE, 0), [""; 0]);
        assert!(!ui.mouse_released(OUTSIDE, 0, start));
        assert!(
            !ui.mouse_released(ON_ROOT, 0, start),
            "nothing listens there"
        );
        assert!(ui.mouse_released(ON_A, 0, start));
        assert_eq!(log.take(), ["a MouseUp"], "it did not go down there");
    }

    #[test]
    fn hovering_is_a_state_of_all_that_is_under_the_pointer() {
        let kit = Kit::new();
        let (ui, a, b) = two_boxes(&kit);
        a.add_class("hot");
        let log = Log::default();
        let kinds = [EventKind::MouseEnter, EventKind::MouseLeave];
        record(&log, &a, &kinds);
        record(&log, &b, &kinds);
        let hovered = || ui.select("element:hover");

        ui.frame(Instant::now());
        assert_eq!(hovered(), [], "nobody said where the pointer is");
        ui.mouse_moved(ON_A);
        assert_eq!(hovered(), [ui.root().clone(), a.clone()]);
        assert!(a.is_hovered() && !ui.root().is_hovered());
        assert!(ui.root().is_self_or_child_hovered());
        ui.frame(Instant::now());
        assert_eq!(a.style().opacity(), 0.5);
        ui.mouse_moved(ON_B);
        assert_eq!(log.take(), ["a MouseEnter", "a MouseLeave", "b MouseEnter"]);

        // The pointer stays, and what is under it goes.
        b.layout().display(taffy::Display::None);
        ui.frame(Instant::now());
        assert_eq!(hovered(), [ui.root().clone()]);
        ui.mouse_moved(OUTSIDE);
        assert_eq!((hovered(), ui.hovered()), (vec![], None));
        assert_eq!(log.take(), ["b MouseLeave"]);
    }

    #[test]
    fn the_wheel_and_dropped_files_go_to_what_is_under_the_pointer() {
        let kit = Kit::new();
        let (ui, a, _) = two_boxes(&kit);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (wheel, files) = (Rc::clone(&seen), Rc::clone(&seen));
        a.on(EventKind::MouseWheel, move |event| {
            wheel
                .borrow_mut()
                .push(format!("{} {}", event.position, event.delta));
        });
        a.on(EventKind::FileDrop, move |event| {
            files
                .borrow_mut()
                .push(format!("{:?}", event.dropped_files));
        });
        assert!(ui.mouse_scrolled(ON_A, Vec2::NEG_Y));
        assert!(!ui.mouse_scrolled(ON_B, Vec2::NEG_Y));
        assert!(!ui.mouse_scrolled(OUTSIDE, Vec2::NEG_Y));
        assert!(ui.files_dropped(ON_A, vec!["x.png".into()]));
        assert!(!ui.files_dropped(ON_A, Vec::new()));
        assert_eq!(seen.take(), ["[10, 10] [0, -1]", "[\"x.png\"]"]);
    }

    #[test]
    fn a_drag_goes_on_outside_the_window() {
        let kit = Kit::new();
        let (ui, a, b) = two_boxes(&kit);
        let log = Log::default();
        for element in [&a, &b] {
            for kind in [
                EventKind::DragEnter,
                EventKind::DragLeave,
                EventKind::DragUpdate,
                EventKind::DragSourceUpdate,
                EventKind::DragPerform,
                EventKind::DragEnd,
            ] {
                let log = Rc::clone(&log);
                element.on(kind, move |event| {
                    let drag = event.drag.as_ref().expect("a drag");
                    assert_eq!(drag.object::<&str>(), Some(&"thing"));
                    assert_eq!(drag.object::<i32>(), None);
                    let related = event.related.as_ref().map(UIElement::id);
                    let moved = event.position - event.drag_start;
                    let line = format!("{} {kind:?} {related:?} {moved}", event.current.id());
                    log.borrow_mut().push(line);
                });
            }
        }
        a.on(EventKind::MouseDown, |event| {
            let drag = Drag::new("thing", Texture::default());
            assert!(event.current.start_drag(drag));
        });

        ui.mouse_pressed(ON_A, 0);
        assert!(ui.is_dragging());
        ui.mouse_moved(ON_A + Vec2::X);
        ui.mouse_moved(ON_A + Vec2::Y);
        ui.mouse_moved(ON_B);
        assert_eq!(
            log.take(),
            [
                "a DragSourceUpdate None [1, 0]",
                "a DragEnter None [1, 0]",
                "a DragSourceUpdate None [0, 1]",
                "a DragUpdate None [0, 1]",
                "a DragSourceUpdate None [20, 0]",
                "a DragLeave Some(\"b\") [20, 0]",
                "b DragEnter None [20, 0]",
            ]
        );
        ui.mouse_moved(OUTSIDE);
        assert_eq!(
            log.take(),
            [
                "a DragSourceUpdate None [-310, 8990]",
                "b DragLeave None [-310, 8990]",
            ]
        );
        assert!(ui.is_dragging());
        ui.mouse_released(OUTSIDE, 0, Instant::now());
        assert_eq!(
            log.take(),
            ["a DragEnd None [-310, 8990]"],
            "dropped on nothing"
        );
        assert!(!ui.is_dragging());

        ui.mouse_pressed(ON_A, 0);
        ui.mouse_moved(ON_A);
        ui.mouse_released(ON_B, 0, Instant::now());
        assert_eq!(
            log.take(),
            [
                "a DragSourceUpdate None [0, 0]",
                "a DragEnter None [0, 0]",
                "b DragPerform None [20, 0]",
                "a DragEnd Some(\"b\") [20, 0]",
            ]
        );
    }

    #[test]
    fn a_press_moves_the_focus() {
        let kit = Kit::new();
        let (ui, a, b) = two_boxes(&kit);
        let log = Log::default();
        for element in [&a, &b] {
            element.set_focusable(true);
            record(
                &log,
                element,
                &[
                    EventKind::Focus,
                    EventKind::Blur,
                    EventKind::FocusIn,
                    EventKind::FocusOut,
                ],
            );
        }
        ui.mouse_pressed(ON_A, 0);
        assert_eq!(log.take(), ["a FocusIn", "a Focus"]);
        assert!(a.is_focused() && a.has_class("__focused__"));
        assert!(ui.root().is_self_or_child_focused() && !ui.root().is_focused());
        ui.mouse_pressed(ON_A, 0);
        assert_eq!(log.take(), [""; 0]);
        ui.mouse_pressed(ON_B, 0);
        assert_eq!(log.take(), ["a FocusOut", "b FocusIn", "a Blur", "b Focus"]);
        ui.mouse_pressed(ON_ROOT, 0);
        assert_eq!(log.take(), ["b FocusOut", "b Blur"]);
        assert_eq!((ui.focused(), ui.select(":focused")), (None, vec![]));

        // Something in it that takes no focus gives it to what does.
        let icon = kit.child(&a, "icon", "width: 100%; height: 100%");
        ui.settle();
        ui.mouse_pressed(ON_A, 0);
        assert!(icon.is_hovered() && a.is_focused());
        ui.root().set_active(false);
        ui.mouse_pressed(ON_B, 0);
        assert!(!b.is_focused(), "it is in something inactive");

        let elsewhere = kit.element("", "");
        ui.request_focus(Some(&elsewhere));
        assert_eq!(ui.focused(), Some(a));
    }

    #[test]
    fn a_menu_keeps_the_focus_until_it_goes_elsewhere() {
        let kit = Kit::new();
        let (ui, a, b) = two_boxes(&kit);
        let field = kit.child(&a, "field", "width: 5; height: 5");
        field.set_focusable(true);
        b.set_focusable(true);
        let lost = Rc::new(Cell::new(0));
        let counted = Rc::clone(&lost);
        a.set_enforce_focus(move |_| counted.set(counted.get() + 1));
        ui.settle();
        a.focus();
        field.focus();
        assert!(field.is_focused());
        ui.mouse_moved(ON_A);
        field.blur();
        assert_eq!(
            (ui.focused(), lost.get()),
            (Some(a.clone()), 0),
            "taken back"
        );
        assert!(a.has_class("__focused__"));
        b.focus();
        assert_eq!((ui.focused(), lost.get()), (Some(b), 1));
        ui.mouse_moved(OUTSIDE);
        a.focus();
        a.blur();
        assert_eq!((ui.focused(), lost.get()), (None, 2));
    }

    #[test]
    fn an_element_that_leaves_is_forgotten() {
        let kit = Kit::new();
        let (ui, a, b) = two_boxes(&kit);
        a.set_focusable(true);
        ui.mouse_moved(ON_A);
        ui.mouse_pressed(ON_A, 0);
        a.start_drag(Drag::new((), Texture::default()));
        assert!(a.is_focused() && a.is_hovered());
        a.remove_self();
        assert_eq!(
            (ui.focused(), ui.hovered()),
            (None, Some(ui.root().clone()))
        );
        assert_eq!(a.classes(), [""; 0]);
        assert_eq!(ui.drag().map(|drag| drag.source), Some(None));
        ui.frame(Instant::now());
        assert_eq!(ui.hovered(), Some(b), "it moved up");
        ui.mouse_released(ON_A, 0, Instant::now());
        assert!(!ui.is_dragging());
    }

    #[test]
    fn a_listener_may_remove_what_it_is_told_about() {
        let kit = Kit::new();
        let remove = |element: &UIElement| {
            let element = element.clone();
            move |_: &mut UIEvent| {
                element.remove_self();
            }
        };
        let log = Log::default();

        // What was to get the focus.
        let (ui, a, b) = two_boxes(&kit);
        a.set_focusable(true).focus();
        b.set_focusable(true);
        a.on(EventKind::FocusOut, remove(&b));
        b.focus();
        assert_eq!((ui.focused(), a.has_class("__focused__")), (None, false));
        assert!(!b.has_class("__focused__"));

        // What had it, as a popup does that closes when it loses the focus.
        let (ui, a, b) = two_boxes(&kit);
        a.set_focusable(true).focus();
        b.set_focusable(true);
        a.on(EventKind::FocusOut, remove(&a));
        b.focus();
        assert_eq!((ui.focused(), b.has_class("__focused__")), (Some(b), true));

        // What is under the pointer.
        let (ui, a, _) = two_boxes(&kit);
        record(&log, &a, &[EventKind::MouseEnter]);
        a.on(EventKind::MouseMove, remove(&a));
        ui.mouse_moved(ON_A);
        ui.mouse_moved(OUTSIDE);
        assert_eq!(log.take(), [""; 0]);
        assert_eq!(a.classes(), [""; 0]);

        // What was pressed, and what was clicked.
        for kind in [EventKind::MouseDown, EventKind::MouseUp, EventKind::Click] {
            let (ui, a, _) = two_boxes(&kit);
            let weak = a.downgrade();
            record(&log, &a, &[EventKind::DoubleClick]);
            a.on(kind, |event| {
                event.current.remove_self();
            });
            drop(a);
            for _ in 0..2 {
                ui.mouse_pressed(ON_A, 0);
                ui.mouse_released(ON_A, 0, Instant::now());
            }
            assert_eq!(log.take(), [""; 0], "{kind:?}");
            assert!(weak.upgrade().is_none(), "{kind:?} holds on to it");
        }

        // The drag itself.
        let (ui, a, b) = two_boxes(&kit);
        record(&log, &b, &[EventKind::DragEnter]);
        let running = ui.clone();
        a.on(EventKind::DragSourceUpdate, move |_| {
            running.stop_drag(None)
        });
        a.start_drag(Drag::new((), Texture::default()));
        ui.mouse_moved(ON_B);
        assert_eq!((log.take().len(), ui.is_dragging()), (0, false));
        b.start_drag(Drag::new((), Texture::default()));
        ui.mouse_moved(ON_B);
        assert_eq!(log.take(), ["b DragEnter"], "the next one starts afresh");
    }

    #[test]
    fn keys_go_to_the_focus_and_chords_are_commands() {
        let kit = Kit::new();
        let (ui, a, b) = two_boxes(&kit);
        let log = Log::default();
        for element in [ui.root(), &a, &b] {
            let log = Rc::clone(&log);
            element.on(EventKind::ExecuteCommand, move |event| {
                let command = event.command.clone().unwrap_or_default();
                log.borrow_mut()
                    .push(format!("{} {command}", event.current.id()));
            });
        }
        let key = |letter: u8, modifiers| {
            ui.key_pressed(letter.into(), 0, modifiers);
            log.take()
        };

        // Nobody has the focus, and nobody wants it.
        assert_eq!(key(b'C', CTRL), [""; 0]);
        assert!(!ui.key_released(65, 0, CTRL) && !ui.char_typed('a'));
        b.on(EventKind::ValidateCommand, |event| {
            if event.command.as_deref() == Some("paste") {
                event.stop_propagation();
            }
        });
        assert_eq!(key(b'C', CTRL), [""; 0]);
        assert_eq!(key(b'V', CTRL), ["b paste", "root paste"]);
        assert!(ui.dispatch_command("paste") && !ui.dispatch_command("cut"));
        log.take();
        b.set_active(false);
        assert_eq!(key(b'V', CTRL), [""; 0]);

        a.set_focusable(true).focus();
        let typed = Rc::new(Cell::new(None));
        let heard = Rc::clone(&typed);
        a.on(EventKind::CharTyped, move |event| {
            heard.set(event.character)
        });
        assert!(ui.char_typed('ก') && !ui.key_released(65, 0, CTRL));
        assert_eq!(typed.get(), Some('ก'));
        assert_eq!(key(b'Z', CTRL), ["a undo", "root undo"]);
        let shift = Modifiers {
            shift: true,
            ..CTRL
        };
        assert_eq!(key(b'Z', shift), ["a redo", "root redo"]);
        assert_eq!(key(b'C', shift), [""; 0]);
        assert_eq!(key(b'C', Modifiers::default()), [""; 0]);
        assert_eq!(key(b'C', Modifiers { alt: true, ..CTRL }), [""; 0]);
        assert!(!ui.key_pressed(i32::MAX, 0, CTRL));
        assert!(!ui.dispatch_command("copy"), "heard, and not taken");
        assert_eq!(log.take().len(), 2);

        // A keymap has seen it, whatever it made of it.
        let mut keymap = a.on(EventKind::KeyDown, |event| event.is_keymap_resolved = true);
        assert_eq!(key(b'C', CTRL), [""; 0]);
        keymap.unsubscribe();
        assert_eq!(key(b'C', CTRL), ["a copy", "root copy"]);
        a.on(EventKind::KeyDown, UIEvent::stop_propagation);
        assert_eq!(key(b'C', CTRL), [""; 0]);
    }

    #[test]
    fn tooltips_come_from_the_nearest_that_has_any() {
        let kit = Kit::new();
        let (ui, a, _) = two_boxes(&kit);
        ui.root().style().set_tooltips(vec!["root".to_owned()]);
        a.style().set_tooltips(vec!["a".to_owned()]);
        ui.settle();
        assert_eq!(ui.tooltips(), None);
        ui.mouse_moved(ON_A);
        assert_eq!(ui.tooltips(), Some(vec!["a".to_owned()]));
        ui.mouse_moved(ON_B);
        assert_eq!(ui.tooltips(), Some(vec!["root".to_owned()]));
        a.on(EventKind::HoverTooltips, |event| {
            event.tooltips = Some(vec!["asked".to_owned()]);
        });
        ui.mouse_moved(ON_A);
        assert_eq!(ui.tooltips(), Some(vec!["asked".to_owned()]));
        a.start_drag(Drag::new((), Texture::default()));
        assert_eq!(ui.tooltips(), None);
    }

    #[test]
    fn a_tick_reaches_what_listens_from_the_inside_out() {
        let kit = Kit::new();
        let root = kit.element("root", "");
        let panel = kit.child(&root, "panel", "");
        let inner = kit.child(&panel, "inner", "");
        let ui = kit.run(&root, 10, 10, "");
        let log = Log::default();
        let tick = || {
            ui.tick();
            log.take()
        };
        assert_eq!(tick(), [""; 0]);
        record(&log, &root, &[EventKind::Tick]);
        record(&log, &inner, &[EventKind::Tick]);
        assert_eq!(tick(), ["inner Tick", "root Tick"]);
        panel.set_active(false);
        assert_eq!(tick(), ["root Tick"]);
        panel
            .set_active(true)
            .layout()
            .display(taffy::Display::None);
        ui.settle();
        assert_eq!(tick(), ["root Tick"]);
        let late = kit.child(&root, "late", "");
        let mut listener = late.on(EventKind::Tick, |event| {
            event.current.remove_self();
        });
        assert_eq!(tick(), ["root Tick"]);
        assert_eq!(late.parent(), None);
        listener.unsubscribe();
        assert_eq!(ui.ticks(), 5);
    }

    #[test]
    fn a_frame_callback_runs_before_the_layout_of_its_frame() {
        let kit = Kit::new();
        let root = kit.element("root", "width: 1; height: 1");
        let ui = kit.run(&root, 100, 100, "");
        let wide = root.clone();
        let mut callback = ui.on_frame(move |_| {
            wide.layout().width(wide.size().x * 2.0);
        });
        ui.frame(Instant::now());
        ui.frame(Instant::now());
        assert_eq!(root.size().x, 4.0);
        callback.unsubscribe();
        ui.frame(Instant::now());
        assert_eq!(root.size().x, 4.0);
    }

    // ---- culling, drawing and hit testing ----

    const VIEW: Rect = Rect::of_absolute(0, 0, 100, 100);

    fn drawn(ui: &ModularUI, viewport: Rect) -> Vec<(DrawPhase, UIElement, DrawFrame)> {
        let mut drawn = Vec::new();
        ui.draw(Mat4::IDENTITY, viewport, &mut |phase, element, frame| {
            drawn.push((phase, element.clone(), *frame));
        });
        drawn
    }

    /// `UISubtreeCulling.Mode.OFF`: every element asked by itself.
    fn drawn_without_culling(
        element: &UIElement,
        origin: Vec2,
        pose: Mat4,
        scissor: Rect,
        out: &mut Vec<(DrawPhase, UIElement)>,
    ) {
        if !element.is_displayed() || !element.is_visible() || element.style().opacity() <= 0.0 {
            return;
        }
        let position = origin + element.location();
        let pose = pose * element.transform_at(position);
        let (min, max) = project(&pose, position, position + element.size());
        let is_seen = is_on_screen(min, max, scissor);
        if is_seen {
            out.push((DrawPhase::Begin, element.clone()));
        }
        let mut inner = scissor;
        if !element.style().is_overflow_visible() {
            let (start, size) = element.content_box(position);
            let (min, max) = project(&pose, start, start + size);
            inner = scissor.intersects(outward(min, max));
        }
        if inner.width() > 0 && inner.height() > 0 {
            for child in element.sorted_children().iter().rev() {
                drawn_without_culling(child, position, pose, inner, out);
            }
        }
        if is_seen {
            out.push((DrawPhase::End, element.clone()));
        }
    }

    fn hit_without_culling(
        element: &UIElement,
        origin: Vec2,
        point: Vec2,
    ) -> Option<(UIElement, i32)> {
        if !element.is_displayed() || !element.is_visible() || element.style().opacity() <= 0.0 {
            return None;
        }
        let position = origin + element.location();
        let point = transform_point(&element.transform_at(position).inverse(), point);
        let (start, size) = element.content_box(position);
        let mut best: Option<(UIElement, i32)> = None;
        if element.style().is_overflow_visible() || is_within(point, start, size) {
            for child in element.sorted_children() {
                let hit = hit_without_culling(&child, position, point);
                if hit.as_ref().map(|hit| hit.1) > best.as_ref().map(|best| best.1) {
                    best = hit;
                }
            }
        }
        let own = is_within(point, position, element.size()).then(|| (element.clone(), 0));
        best.or(own)
            .map(|(hit, z)| (hit, z + element.style().z_index()))
    }

    /// Something that sticks out of what it is in, now and then.
    fn random_style(rng: &mut Rng) -> String {
        let mut number = |from: i32, to: i32| from + rng.next_i32_below(to - from);
        let mut style = format!("width: {}; height: {};", number(0, 60), number(0, 40));
        if number(0, 2) == 0 {
            let (left, top) = (number(-80, 120), number(-80, 120));
            style += &format!("position: absolute; left: {left}; top: {top};");
        }
        match number(0, 12) {
            0 => style += "transform: rotate(30) scale(1.5);",
            1 => style += "transform: translate(-40, 25);",
            2 => style += "overflow: hidden; padding-all: 3;",
            3 => style += "z-index: 2;",
            4 => style += "z-index: -1; opacity: 0.5;",
            5 => style += "display: none;",
            6 => style += "opacity: 0;",
            7 => style += "transform: scale(0);",
            _ => {}
        }
        style
    }

    #[test]
    fn culling_changes_nothing_that_is_seen_or_hit() {
        let kit = Kit::new();
        let mut rng = Rng::from_seed(7);
        let mut skipped = 0;
        for _ in 0..40 {
            let root = kit.element("root", "width: 100%; height: 100%");
            let ui = kit.run(&root, 100, 100, "");
            let mut elements = vec![root.clone()];
            for step in 0..45 {
                let at = rng.next_usize_below(elements.len());
                match rng.next_i32_below(if step < 25 { 1 } else { 4 }) {
                    0 | 1 => {
                        let style = random_style(&mut rng);
                        elements.push(kit.child(&elements[at], "", &style));
                    }
                    2 if at > 0 => {
                        let style = random_style(&mut rng);
                        restyle(&elements[at], &style);
                    }
                    _ if at > 0 => {
                        let to = rng.next_usize_below(elements.len());
                        elements[to].add_child(&elements[at]);
                    }
                    _ => {}
                }
                if step < 25 {
                    continue;
                }
                // After every change, for bounds that are out of date are the danger.
                ui.settle();
                let viewport = Rect::of_absolute(10, 10, 60, 50);
                let mut expected = Vec::new();
                drawn_without_culling(&root, Vec2::ZERO, Mat4::IDENTITY, viewport, &mut expected);
                let drawn = drawn(&ui, viewport).into_iter();
                let drawn: Vec<_> = drawn.map(|(phase, element, _)| (phase, element)).collect();
                assert_eq!(drawn, expected);
                for _ in 0..10 {
                    let point = Vec2::new(rng.next_f32(), rng.next_f32()) * 160.0 - 30.0;
                    let expected = hit_without_culling(&root, Vec2::ZERO, point);
                    assert_eq!(ui.hit_test(point), expected.map(|hit| hit.0), "{point}");
                }
                skipped += elements
                    .iter()
                    .filter(|element| {
                        let position = element.position();
                        element.placement(position, &Mat4::IDENTITY, viewport) == Placement::Outside
                    })
                    .count();
            }
        }
        assert!(
            skipped > 1000,
            "{skipped} is too few to have tested anything"
        );
    }

    /// Counts how often it is asked about what is in it.
    #[derive(Default)]
    struct Probe {
        asked: Rc<Cell<usize>>,
        overrides: Overrides,
    }

    impl Widget for Probe {
        fn element_name(&self) -> &str {
            "probe"
        }

        fn overrides(&self) -> Overrides {
            self.overrides
        }

        fn contains_point(&self, _: &UIElement, _: Vec2) -> bool {
            self.asked.set(self.asked.get() + 1);
            false
        }

        fn draws_children(&self) -> bool {
            self.asked.set(self.asked.get() + 1);
            true
        }
    }

    #[test]
    fn a_subtree_out_of_view_is_not_walked() {
        let kit = Kit::new();
        let scene = |overrides: Overrides| {
            let root = kit.element("root", "width: 100%; height: 100%");
            let away = kit.child(
                &root,
                "",
                "position: absolute; left: 500; width: 9; height: 9",
            );
            let asked = Rc::new(Cell::new(0));
            let probe = Probe {
                asked: Rc::clone(&asked),
                overrides,
            };
            let probe = UIElement::new(kit.elements.properties(), probe);
            away.add_child(&probe);
            let ui = kit.run(&root, 100, 100, "");
            (ui, probe, asked)
        };
        let point = Vec2::new(5.0, 5.0);

        let (ui, probe, asked) = scene(Overrides::default());
        drawn(&ui, VIEW);
        ui.hit_test(point);
        assert_eq!(asked.get(), 0);
        // One in it that reaches into view changes that.
        let far = kit.child(
            &probe,
            "far",
            "position: absolute; left: -500; width: 9; height: 9",
        );
        ui.settle();
        let last = drawn(&ui, VIEW).pop().map(|(_, element, _)| element);
        assert_eq!((last, asked.get()), (Some(ui.root().clone()), 1));
        assert_eq!(ui.hit_test(point), Some(far));

        let (ui, _, asked) = scene(Overrides {
            draws_outside_box: true,
            hits_outside_box: false,
        });
        ui.hit_test(point);
        assert_eq!(asked.get(), 0);
        drawn(&ui, VIEW);
        assert_eq!(asked.get(), 1, "it may draw anywhere");

        let (ui, _, asked) = scene(Overrides {
            draws_outside_box: false,
            hits_outside_box: true,
        });
        drawn(&ui, VIEW);
        assert_eq!(asked.get(), 0);
        ui.hit_test(point);
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn drawing_goes_from_back_to_front_and_clips() {
        let kit = Kit::new();
        let root = kit.element("root", "width: 100%; height: 100%");
        let above = kit.child(&root, "above", "z-index: 1; width: 10; height: 10");
        let list = kit.child(
            &root,
            "list",
            "width: 40; height: 20; padding-all: 2; overflow: hidden",
        );
        let row = kit.child(&list, "row", "width: 90; height: 30");
        kit.child(&list, "below", "height: 10");
        let ui = kit.run(&root, 100, 100, "");
        let drawn = drawn(&ui, VIEW);
        let order: Vec<_> = drawn
            .iter()
            .map(|(phase, element, _)| format!("{phase:?} {}", element.id()))
            .collect();
        assert_eq!(
            order,
            [
                "Begin root",
                "Begin list",
                "Begin row",
                "End row",
                "End list",
                "Begin above",
                "End above",
                "End root",
            ]
        );
        let frame = |wanted: &UIElement| {
            let found = drawn.iter().find(|(_, element, _)| element == wanted);
            found.map(|(_, _, frame)| *frame).unwrap()
        };
        assert_eq!(frame(&list).scissor, VIEW);
        assert_eq!(frame(&row).scissor, Rect::of_absolute(2, 12, 38, 28));
        assert_eq!(frame(&row).position, Vec2::new(2.0, 12.0));
        assert_eq!(frame(&above).pose.w_axis.z, 1.0);

        // What is clipped is not hit, and the front covers the back.
        assert_eq!(ui.hit_test(Vec2::new(30.0, 25.0)), Some(row));
        assert_eq!(ui.hit_test(Vec2::new(60.0, 25.0)), Some(root.clone()));
        restyle(&list, "margin-top: -5");
        ui.settle();
        let covered = Vec2::new(5.0, 8.0);
        assert_eq!(ui.hit_test(covered), Some(above.clone()));
        above.set_allow_hit_test(false);
        assert_eq!(ui.hit_test(covered).unwrap().id(), "row".into());
        list.set_visible(false);
        assert_eq!(ui.hit_test(covered), Some(root));
    }

    #[test]
    fn a_transform_moves_what_is_seen_and_not_the_layout() {
        let kit = Kit::new();
        let root = kit.element("root", "width: 100%; height: 100%");
        let card = kit.child(
            &root,
            "card",
            "width: 20; height: 20; transform: translate(50, 20) scale(2)",
        );
        let dot = kit.child(&card, "dot", "width: 5; height: 5");
        let ui = kit.run(&root, 100, 100, "");
        assert_eq!(card.position(), Vec2::ZERO);
        // Twice as large around its middle, and moved: from 40 to 80 and from 10 to 50.
        assert_eq!(ui.hit_test(Vec2::new(45.0, 35.0)), Some(card.clone()));
        assert_eq!(ui.hit_test(Vec2::new(5.0, 5.0)), Some(root.clone()));
        assert_eq!(ui.hit_test(Vec2::new(41.0, 12.0)), Some(dot.clone()));
        let point = Vec2::new(44.0, 26.0);
        assert!((dot.to_local(point) - Vec2::new(2.0, 8.0)).length() < 1e-4);
        assert!(card.is_mouse_over(point) && !dot.is_mouse_over(point));
        let moved = dot.to_local_distance(Vec2::new(4.0, 2.0));
        assert!((moved - Vec2::new(2.0, 1.0)).length() < 1e-4);

        // What it hides is hidden where it is seen.
        restyle(&card, "overflow: hidden");
        restyle(&dot, "width: 100");
        ui.settle();
        assert_eq!(ui.hit_test(Vec2::new(75.0, 12.0)), Some(dot));
        assert_eq!(ui.hit_test(Vec2::new(85.0, 12.0)), Some(root));
    }

    #[test]
    fn extra_areas_leave_out_what_is_inside_another() {
        let kit = Kit::new();
        let root = kit.element("root", "width: 50; height: 50; position: absolute");
        kit.child(&root, "in", "width: 10; height: 10");
        kit.child(
            &root,
            "out",
            "position: absolute; left: 45; width: 10; height: 10",
        );
        let hidden = kit.child(&root, "hidden", "width: 90; height: 1");
        hidden.set_visible(false);
        let ui = kit.run(&root, 100, 100, "");
        let expected = [
            Rect::of_relative(0, 0, 50, 50),
            Rect::of_relative(45, 0, 10, 10),
        ];
        assert_eq!(ui.extra_areas(), expected);
    }

    // ---- files and the inspector ----

    /// A widget with a part of its own, a setting, and somewhere to put children.
    #[derive(Default)]
    struct Panel {
        title: RefCell<String>,
    }

    impl Widget for Panel {
        fn element_name(&self) -> &str {
            "panel"
        }

        fn init(&self, element: &UIElement) {
            let content = UIElement::new(element.style_bag().registry(), Plain);
            content.layout().height(30.0);
            element.layout().width(50.0);
            element.add_child(&content);
        }

        fn content_host(&self, element: &UIElement) -> UIElement {
            element.children().remove(0)
        }

        fn style_groups(&self) -> &'static [StyleGroup] {
            &[("PanelStyle", &[PropertyRegistry::HOVER_BACKGROUND])]
        }

        fn save(&self) -> CompoundTag {
            let title = json!(*self.title.borrow());
            [("title".to_owned(), title)].into_iter().collect()
        }

        fn load(&self, _: &UIElement, saved: &CompoundTag) {
            let title = saved.get("title").and_then(Value::as_str);
            self.title.replace(title.unwrap_or_default().to_owned());
        }

        fn load_xml(&self, _: &UIElement, xml: &Element) {
            let title = xml.attribute("title").unwrap_or_default();
            self.title.replace(title.to_owned());
        }

        fn load_xml_child(&self, _: &UIElement, xml: &Element, _: &XmlLoader<'_>) -> bool {
            let is_title = xml.name == "title";
            if is_title {
                self.title.replace(xml.text_content());
            }
            is_title
        }
    }

    fn kit_with_panel() -> Kit {
        let mut kit = Kit::new();
        assert!(kit.elements.register(Panel::default));
        assert!(!kit.elements.register(Panel::default));
        kit
    }

    #[test]
    fn what_a_widget_makes_is_its_own() {
        let kit = kit_with_panel();
        assert_eq!(
            kit.elements.names().collect::<Vec<_>>(),
            ["element", "panel"]
        );
        assert!(kit.elements.create("slider").is_none());
        let panel = kit.elements.create("panel").unwrap();
        assert!(panel.widget::<Panel>().is_some() && panel.widget::<Plain>().is_none());
        let content = panel.children().remove(0);
        assert!(content.is_internal() && !panel.is_internal());
        assert_eq!(panel.save()["title"], "");
        assert_eq!(panel.save().get("inline"), None, "a default is not saved");

        let mine = kit.child(&content, "mine", "");
        panel.clear_external_children();
        assert_eq!((mine.parent(), content.parent()), (None, Some(panel)));
    }

    #[test]
    fn an_element_is_saved_and_comes_back() {
        let kit = kit_with_panel();
        let root = kit.element("root", "width: 50%; background: #ff0000");
        root.add_class("wide").add_class("__hovered__");
        root.set_focusable(true);
        let panel = kit.elements.create("panel").unwrap();
        panel
            .widget::<Panel>()
            .unwrap()
            .title
            .replace("Hi".to_owned());
        root.add_child(&panel);
        let content = panel.children().remove(0);
        content.add_class("body");
        let deep = kit.child(&content, "deep", "");
        deep.set_visible(false).set_active(false);

        let saved = root.encode();
        assert_eq!(
            saved,
            json!({
                "type": "element",
                "data": {
                    "id": "root",
                    "focusable": true,
                    "inline": { "width": "50%", "background": "#ffff0000" },
                    "classes": ["wide"],
                    "children": [{
                        "index": 0,
                        "type": "panel",
                        "data": {
                            "title": "Hi",
                            "internal": [{
                                "classes": ["body"],
                                "children": [{
                                    "index": 0,
                                    "type": "element",
                                    "data": { "id": "deep", "isVisible": false, "isActive": false },
                                }],
                            }],
                        },
                    }],
                },
            })
        );
        let copy = kit.elements.decode(&saved);
        assert_eq!(copy.encode(), saved);
        assert_eq!(kit.elements.copy(&copy).encode(), saved);
        let deep = copy.find("deep").unwrap();
        assert!(deep.has_class("__disabled__") && !deep.is_visible());

        // Loading over something leaves nothing of it.
        let Value::Object(empty) = json!({}) else {
            unreachable!()
        };
        copy.load(&empty, &kit.elements);
        assert_eq!(copy.save(), empty);
        assert_eq!(deep.path().len(), 1, "nothing holds the panel it was in");
    }

    #[test]
    fn odd_files_load_as_far_as_they_go() {
        let kit = Kit::new();
        let element = kit.elements.decode(&json!({
            "type": "mod:gone",
            "data": {
                "id": "kept",
                "isVisible": 0,
                "isActive": 1,
                "focusable": "yes",
                "inline": { "width": 5, "height": [], "no-such": 1 },
                "classes": ["a", 7, "", "a"],
                "internal": [{}, 5],
                "children": [{ "index": 90 }, 3, { "index": -1, "data": { "id": "last" } }],
            },
        }));
        assert_eq!(
            (&*element.element_name(), &*element.id()),
            ("element", "kept")
        );
        assert!(!element.is_visible() && element.is_active() && !element.is_focusable());
        assert_eq!(element.classes(), ["a"]);
        assert_eq!(element.save()["inline"], json!({ "width": "5px" }));
        assert_eq!(element.children().len(), 3);
        assert_eq!(element.children()[2].id(), "last".into());
        assert_eq!(
            kit.elements.decode(&json!(null)).encode()["data"],
            json!({})
        );
    }

    #[test]
    fn an_undo_of_a_container_leaves_what_is_in_it() {
        let kit = Kit::new();
        let root = kit.element("root", "");
        let history = root.create_history_recorder().unwrap();
        let before = history();
        kit.child(&root, "child", "");
        root.set_id("renamed");
        restyle(&root, "width: 9");
        let after = history();
        assert!(before.same_target(&after));
        assert!(before.execute());
        assert_eq!((root.id(), root.children().len()), ("root".into(), 1));
        assert_eq!(root.save().get("inline"), None);
        assert!(after.execute());
        assert_eq!(root.id(), "renamed".into());
        assert_eq!(root.save()["inline"], json!({ "width": "9px" }));
    }

    #[test]
    fn a_ui_is_read_from_xml() {
        let mut kit = kit_with_panel();
        let sheet = Stylesheet::parse(kit.elements.properties(), "#deep { height: 7; }");
        kit.sheets.register_builtin("ldlib2:lss/test.lss", sheet);
        let xml = Element::parse(
            r##"<ldlib2-ui>
                <style>.wide { width: 80; }</style>
                <stylesheet location="ldlib2:lss/test.lss"/>
                <stylesheet location="ldlib2:lss/gone.lss"/>
                <root id="top" class=" wide  open " style="height: 60; no-such: 1; top: x">
                    text
                    <panel title="attribute">
                        <title>tag</title>
                        <element id="deep" focusable="true" visible="false" active="false"/>
                        <internal index="0" class="body"/>
                        <internal index="4" class="none"/>
                        <style>#deep { width: 3; }</style>
                    </panel>
                    <unheard-of/>
                </root>
            </ldlib2-ui>"##,
        );
        let ui = UI::from_xml(&xml.unwrap(), &kit.loader());
        let ui = ModularUI::new(ui, Instant::now());
        ui.init(Size::of(100, 100));
        let deep = ui.find("deep").unwrap();
        assert_eq!(
            boxes(&[ui.root().clone(), deep.clone()]),
            ["top: 10 20 80 60", "deep: 10 20 3 7"]
        );
        assert!(deep.is_focusable() && !deep.is_visible() && !deep.is_active());
        let panel = &ui.root().children()[0];
        assert_eq!(ui.root().children().len(), 1);
        assert_eq!(*panel.widget::<Panel>().unwrap().title.borrow(), "tag");
        assert_eq!(deep.parent().unwrap().classes(), ["body"]);
        assert_eq!(ui.root().classes(), ["wide", "open", "__root__"]);
    }

    #[test]
    fn local_stylesheets_reach_what_is_inside() {
        let kit = Kit::new();
        let (ui, a, b) = two_boxes(&kit);
        let sheet = |lss: &str| Stylesheet::parse(kit.elements.properties(), lss);
        let own = sheet("element { opacity: 0.25; }");
        a.add_local_stylesheet(own.clone())
            .add_local_stylesheet(own.clone());
        ui.settle();
        assert_eq!((a.style().opacity(), b.style().opacity()), (0.25, 1.0));
        assert!(a.remove_local_stylesheet(&own) && !a.remove_local_stylesheet(&own));
        ui.settle();
        assert_eq!(a.style().opacity(), 1.0);
    }

    #[test]
    fn the_inspector_edits_the_element() {
        let kit = kit_with_panel();
        let panel = kit.elements.create("panel").unwrap();
        panel.add_class("__hovered__");
        let mut group = ConfiguratorGroup::default();
        panel.build_configurator(&mut group);
        assert_eq!(panel.configurable_name(), "panel");
        fn find<'a>(group: &'a ConfiguratorGroup, name: &str) -> Option<&'a Configurator> {
            group.configurators.iter().find_map(|row| {
                let inner = row.as_group().and_then(|group| find(group, name));
                (row.name == name).then_some(row).or(inner)
            })
        }
        let value = |name: &str| find(&group, name).and_then(Configurator::as_value).unwrap();

        assert!(value("id").edit(json!("shop")).is_some());
        let undo = value("UIElement.isVisible").edit(json!(false)).unwrap();
        assert!(
            value("UIElement.class")
                .edit(json!(["a", "b", "a"]))
                .is_some()
        );
        assert_eq!((panel.id(), panel.is_visible()), ("shop".into(), false));
        assert!(undo.undo() && panel.is_visible());
        assert_eq!(panel.classes(), ["__hovered__", "a", "b"]);
        assert_eq!(value("UIElement.class").children().len(), 2);

        // A default shows until there is an inline value, and again after that is reset.
        let width = value("property.width");
        assert_eq!(
            (width.binding.get(), width.value()),
            (Value::Null, json!("50px"))
        );
        assert!(width.edit(json!("25%")).is_some());
        assert!(width.edit(json!("wide")).is_none());
        assert_eq!(panel.save()["inline"], json!({ "width": "25%" }));
        assert!(width.binding.edit(Value::Null).is_some());
        assert_eq!(width.value(), json!("50px"));

        assert!(value("property.opacity").edit(json!(0.5)).is_some());
        assert!(
            value("property.opacity").edit(json!(1.5)).is_none(),
            "out of range"
        );
        assert!(value("property.display").edit(json!("grid")).is_some());
        assert!(value("property.display").edit(json!("table")).is_none());
        assert!(value("property.color").edit(json!(0xff00)).is_some());
        assert!(find(&group, "PanelStyle").is_some());
        assert!(
            value("property.hover-background")
                .edit(json!("#fff"))
                .is_some()
        );
        assert_eq!(panel.save()["inline"]["display"], json!("grid"));
    }
}
