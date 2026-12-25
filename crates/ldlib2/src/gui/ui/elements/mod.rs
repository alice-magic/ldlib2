//! `gui.ui.elements` — controls, scrollers and text, and the panels and dialogs made of them.
//!
//! # How it is split
//!
//! By what the classes share, and not one file for each. Java repeats itself across siblings that have
//! no common base, and such siblings are one struct here, with a constructor for each name:
//!
//! | File | Java | One struct for |
//! |---|---|---|
//! | [`controls`] | `Button`, `Switch`, `Toggle`, `ToggleGroupElement`, `BindableValue` | |
//! | [`range`] | `Slider`, `Scroller`, `ProgressBar` | the first two, both ways: [`RangeBar`](range::RangeBar) |
//! | [`scroll`] | `ScrollerView`, `VirtualScrollerView`, `VirtualHeightIndex` | both views |
//! | [`container`] | `Tab`, `TabView`, `SplitView` | the split view, both ways |
//! | [`selector`] | `Selector`, `SearchComponent` | both |
//! | [`text`] | `TextElement`, `Label`, `LocalizedNumberText` | the first two |
//! | [`edit`] | what `TextField` and `TextArea` each do to their text | |
//! | [`text_field`] | `TextField`, `TagField` | |
//! | [`text_area`] | `TextArea`, `CodeEditor` | both |
//! | [`code`] | the rest of `codeeditor` | |
//! | [`slots`] | `InventorySlots` | |
//! | [`stacks`] | `ItemSlot`, `FluidSlot` | what the two draw: [`SlotView`](stacks::SlotView) |
//! | [`menu`] | `Menu` | |
//! | [`dialog`] | `Dialog`, `DialogSizeStore` | |
//! | [`file_dialog`] | `Dialog.showFileDialog`, `FileDialogActions`, `FileDialogDefaults` | |
//! | [`tree_list`] | `TreeList` | |
//! | [`library`] | `ItemLibraryPanel`, `ILibraryItem` | |
//! | [`tag_tree`] | what `StructuredTagEditor` does to its tag | |
//! | [`tag_editor`] | `StructuredTagEditor` | |
//! | [`color`] | `ColorSelector` | |
//! | [`graph_view`] | `GraphView`, `GraphViewLod` | |
//! | [`scene`] | `Scene` | |
//! | [`inspector`] | `Inspector` | |
//! | [`template`] | `UITemplateElement` | |
//! | [`keywords`] | the enums of `gui.ui.data` that these read | |
//!
//! The file dialog is apart from the dialog it is in, for it is a browser over
//! [`AssetFiles`](crate::utils::assets::AssetFiles) and the other is a window. The tag editor is in two
//! for the reason the text fields are: what is done to the tag holds without an element to show it.
//!
//! Every struct is a [`Widget`], used as `widget.rs` has it: [`Toolkit::element`] puts one into an
//! element, and [`UIElement::widget`] gives it back. The parts Java has as `public final` fields are
//! fields here too, each an element that can be styled.
//!
//! # The game
//!
//! [`Game`] is all that these ask of it: how wide a text is, what a key is translated to, the
//! clipboard, and to play a sound. `()` is a game with none of that, which is what a server is.
//!
//! What the panels ask besides is there too: what an item or a fluid is called, the system's folder
//! windows, and the templates. *Which* item a slot shows is not. That differs from slot to slot, and is
//! given to each: [`bind_source`].
//!
//! # Binding
//!
//! `BindableUIElement` is a base class with a list of listeners. Here it is a field, [`Bound`], and the
//! trait [`Bindable`], for code that takes any such widget: [`bind_source`] is the only one. The
//! configurator does not cover it, for a [`Binding`] is asked for a value and never tells of one.
//! `IObserver` is a listener, and what it had besides, being told of ticks, is one for
//! [`EventKind::Tick`]. `IDataProvider` is in [`gui::sync`](crate::gui::sync), and so is what binds a
//! widget to a value on a server.
//!
//! # No builders
//!
//! The `.dsl.kt` files have a `Spec` for every class, with a nullable field for every setter, and a
//! `build` that calls those that were set. That is worth it where a constructor cannot be followed by
//! an expression. The setters here return `&Self` and chain, and a struct literal is out of the question
//! for a struct that holds its own elements, so there is nothing left for a builder to do. What is
//! declared and not coded is XML.
//!
//! # Drawing
//!
//! Is the renderer's. Where Java's `draw` methods decide something first, that is a method that returns
//! it: [`Button::texture`](controls::Button::texture), [`TextElement::drawn`](text::TextElement::drawn),
//! [`TextField::view`](text_field::TextField::view). Carets blink there, half a second on and half off.

pub mod code;
pub mod color;
pub mod container;
pub mod controls;
pub mod dialog;
pub mod edit;
pub mod file_dialog;
pub mod graph_view;
pub mod inspector;
pub mod keywords;
pub mod library;
pub mod menu;
pub mod range;
pub mod scene;
pub mod scroll;
pub mod selector;
pub(crate) mod skin;
pub mod slots;
pub mod stacks;
pub mod tag_editor;
pub mod tag_tree;
pub mod template;
pub mod text;
pub mod text_area;
pub mod text_field;
pub mod tree_list;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, from_value, to_value};
use taffy::Display;

use super::style::engine::StyleChange;
use super::style::properties::{PropertyId, PropertyRegistry};
use super::style::values::{StyleKeyword, StyleValue, Texture};
use super::util::UISound;
use super::widget::{
    ElementRegistry, EventKind, Plain, UI, UIElement, UIEvent, WeakUIElement, Widget,
};
use crate::configurator::accessors::{IConfiguratorAccessor, ValueAccessor};
use crate::configurator::core::{Binding, Configurable, Configurator, Editor, Registry};
use crate::syncdata::Subscription;
use crate::utils::data::{CompoundTag, ItemStack};
use crate::utils::text::Localization;
use crate::utils::xml::{FluidStack, TextStyle};
use keywords::Axis;

// ---- the game ----

/// What the elements ask of the game. Each method has an answer for when there is none.
pub trait Game {
    /// `Font.lineHeight` — the size at which [`Self::text_width`] measures.
    fn line_height(&self) -> f32 {
        9.0
    }

    /// `Font.getSplitter().stringWidth` — how wide a text without line breaks is, at the font's own
    /// size. The width of a text is taken to be the sum of the widths of its characters.
    fn text_width(&self, _text: &str, _style: &TextStyle) -> f32 {
        0.0
    }

    /// `I18n`.
    fn localization(&self) -> Rc<Localization> {
        Rc::default()
    }

    /// `DecimalFormatSymbols.getDecimalSeparator` — what the user writes in 1.5.
    fn decimal_separator(&self) -> char {
        '.'
    }

    /// `keyboardHandler.getClipboard`.
    fn clipboard(&self) -> String {
        String::new()
    }

    /// `ClipboardManager.copyDirect`.
    fn set_clipboard(&self, _text: &str) {}

    /// `UISoundUtils.playSound`.
    fn play_sound(&self, _sound: UISound) {}

    /// `Window.getGuiScale` — how many pixels of the screen a unit of a UI is.
    fn gui_scale(&self) -> f32 {
        1.0
    }

    /// `DrawerHelper.getItemToolTip` — what is said about an item, its name first.
    fn item_tooltips(&self, _stack: &ItemStack) -> Vec<String> {
        Vec::new()
    }

    /// `FluidHelper.getDisplayName`, `getTemperature` and `isLighterThanAir`. `None` for a fluid the game
    /// does not know.
    fn fluid(&self, _stack: &FluidStack) -> Option<FluidInfo> {
        None
    }

    /// The first item with a tag, for a file that says `tag` and not `item`.
    fn first_item_of(&self, _tag: &str) -> Option<String> {
        None
    }

    /// `Util.getPlatform().openFile` — shows a folder in the system's own window, and opens a file with whatever
    /// the system has for it.
    fn open_folder(&self, _folder: &Path) {}

    /// `TinyFileDialogs.tinyfd_selectFolderDialog` — has the user pick a folder in the system's own
    /// window, starting from one, and calls `picked` with it. Always, and on the thread of the UI: with
    /// `None` when there is no window, or the user closed it.
    fn pick_folder(&self, _title: &str, _initial: &Path, picked: FolderPicked) {
        picked(None);
    }

    /// `UIResource.getResource(path)` as a UI: what
    /// [`UITemplate::create_ui`](super::template::UITemplate::create_ui) makes of the template there.
    fn template(&self, _path: &str) -> Option<UI> {
        None
    }

    /// `BuiltInRegistries`, and for its tags `Registry.getTags` — what there is to pick from one. Asked
    /// for whenever a row is made, so keep it: another `Arc` of the same is cheap.
    fn registry(&self, _registry: Registry) -> Arc<[RegistryEntry]> {
        Arc::default()
    }

    /// `ResourceInstance.createSelectorDialog` — has the user pick one of the editor's resources for an
    /// [`Editor::Texture`] or an [`Editor::Renderer`], and calls `picked` with each they try. False when
    /// there are no resources to pick from.
    fn pick_resource(&self, _for: &Editor, _current: &Value, _picked: ResourcePicked) -> bool {
        false
    }
}

/// What [`Game::pick_resource`] calls with a resource. False when it cannot be used.
pub type ResourcePicked = Rc<dyn Fn(Value) -> bool>;

/// Something in a [`Registry`], as a search shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegistryEntry {
    /// `Registry.getKey`, with its namespace.
    pub id: String,
    /// What it is called, translated. Empty for what has no name but its id, like a tag.
    pub name: String,
    /// The item that is its picture: itself, a block's item, a fluid's bucket, a spawn egg.
    pub item: Option<String>,
}

/// What [`Game::pick_folder`] calls once the user is done.
pub type FolderPicked = Box<dyn FnOnce(Option<PathBuf>)>;

/// What a [`FluidSlot`](stacks::FluidSlot) says about a fluid, that only the game knows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FluidInfo {
    /// `getDisplayName`, a translation key.
    pub name: String,
    /// `getTemperature`, in kelvin.
    pub temperature: i32,
    /// `isLighterThanAir`.
    pub is_gas: bool,
}

/// No game at all, or a server.
impl Game for () {}

/// What it takes to make an element: the properties it can have, and the game it is in. A widget keeps
/// a copy, to make its parts with.
#[derive(Clone)]
pub struct Toolkit {
    /// The same that the [`ElementRegistry`] has.
    pub properties: Rc<PropertyRegistry>,
    /// The game.
    pub game: Rc<dyn Game>,
    /// `UITemplateElement.LOADDINGS` — the templates being loaded, for one may be in itself.
    loading: Rc<RefCell<Vec<String>>>,
}

impl Toolkit {
    /// For elements with these properties.
    pub fn new(properties: &Rc<PropertyRegistry>, game: impl Game + 'static) -> Self {
        Self {
            properties: Rc::clone(properties),
            game: Rc::new(game),
            loading: Rc::default(),
        }
    }

    /// `new SomeElement()`.
    pub fn element(&self, widget: impl Widget) -> UIElement {
        UIElement::new(&self.properties, widget)
    }

    /// `new UIElement()`, for a part that stylesheets know by a class.
    pub(crate) fn part(&self, class: &str) -> UIElement {
        let part = self.element(Plain);
        part.add_class(class);
        part
    }

    /// `@LDLRegister` — makes every element of this package known to files. False when a name was taken.
    pub fn register(&self, elements: &mut ElementRegistry) -> bool {
        use color::ColorSelector;
        use container::{SplitView, Tab, TabView};
        use controls::{BindableValue, Button, Switch, Toggle, ToggleGroupElement};
        use graph_view::GraphView;
        use inspector::Inspector;
        use range::{ProgressBar, RangeBar};
        use scene::Scene;
        use scroll::ScrollerView;
        use selector::Selector;
        use stacks::{FluidSlot, ItemSlot};
        use tag_editor::StructuredTagEditor;
        use template::UITemplateElement;
        use text::TextElement;
        use text_area::TextArea;
        use text_field::{TagField, TextField};
        use tree_list::TreeList;

        let mut are_new = true;
        macro_rules! add {
            ($($make:expr),* $(,)?) => {$({
                let kit = self.clone();
                are_new &= elements.register(move || $make(&kit));
            })*};
        }
        add![
            Button::new,
            Switch::new,
            Toggle::new,
            ProgressBar::new,
            ScrollerView::new,
            ScrollerView::virtual_rows,
            Tab::new,
            TabView::new,
            Selector::new,
            Selector::search,
            TextElement::new,
            TextElement::label,
            TextField::new,
            TagField::new,
            TextArea::new,
            TextArea::code_editor,
            slots::InventorySlots::new,
            ItemSlot::new,
            FluidSlot::new,
            TreeList::of_values,
            StructuredTagEditor::new,
            ColorSelector::new,
            GraphView::new,
            Scene::new,
            Inspector::new,
            UITemplateElement::new,
        ];
        for axis in Axis::BOTH {
            add![
                |kit: &_| RangeBar::slider(kit, axis),
                |kit: &_| RangeBar::scroller(kit, axis),
                |kit: &_| SplitView::new(kit, axis),
            ];
        }
        are_new &= elements.register(ToggleGroupElement::default);
        are_new &= elements.register(BindableValue::default);
        are_new
    }
}

// ---- values ----

type Listener<T> = Rc<dyn Fn(&T)>;
type Listeners<T> = Rc<RefCell<Vec<(u64, Listener<T>)>>>;

/// `BindableUIElement<T>` — a value, and who wants to know when it changes.
pub struct Bound<T> {
    value: RefCell<T>,
    listeners: Listeners<T>,
    next: Cell<u64>,
}

impl<T: Default> Default for Bound<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T> Bound<T> {
    /// One that is `value` at first.
    pub fn new(value: T) -> Self {
        Self {
            value: RefCell::new(value),
            listeners: Rc::default(),
            next: Cell::new(0),
        }
    }
}

impl<T: Clone + PartialEq + 'static> Bound<T> {
    /// `getValue`.
    pub fn get(&self) -> T {
        self.value.borrow().clone()
    }

    /// Changes it without telling anyone, for the widget to follow first. False when it is that already.
    pub fn replace(&self, value: T) -> bool {
        let is_new = *self.value.borrow() != value;
        if is_new {
            self.value.replace(value);
        }
        is_new
    }

    /// `notifyListeners`, the first of them first. One may change the value again.
    pub fn notify(&self) {
        let value = self.get();
        let listeners = self.listeners.borrow().clone();
        listeners.iter().for_each(|(_, listener)| listener(&value));
    }

    /// `registerValueListener`. Unsubscribing removes it, and dropping the subscription does not.
    pub fn on_change(&self, listener: impl Fn(&T) + 'static) -> Subscription {
        let id = self.next.get();
        self.next.set(id + 1);
        self.listeners.borrow_mut().push((id, Rc::new(listener)));
        let listeners = Rc::downgrade(&self.listeners);
        Subscription::new(move || {
            let Some(listeners) = listeners.upgrade() else {
                return;
            };
            let at = listeners
                .borrow()
                .iter()
                .position(|(other, _)| *other == id);
            // Dropped after the borrow, for what it holds may do anything when it goes.
            let _removed = at.map(|at| listeners.borrow_mut().remove(at));
        })
    }
}

/// `IBindable<T>`, `IObservable<T>` and `IDataConsumer<T>` — a widget with a value.
pub trait Bindable: Widget {
    /// `T`.
    type Value: Clone + PartialEq + 'static;

    /// Where the value is.
    fn bound(&self) -> &Bound<Self::Value>;

    /// `setValue(value, notify)`. What is out of range is brought into it, and the value there is
    /// already does nothing.
    fn set_value(&self, value: Self::Value, notify: bool);

    /// `getValue`.
    fn value(&self) -> Self::Value {
        self.bound().get()
    }

    /// [`Bound::on_change`].
    fn on_change(&self, listener: impl Fn(&Self::Value) + 'static) -> Subscription {
        self.bound().on_change(listener)
    }
}

/// `bindDataSource(SupplierDataSource.of(supplier))` — makes the widget show what `supplier` gives, now
/// and whenever that is something else in a tick. What a user does to the widget meanwhile stands.
/// `None` when `element` is not a `W`.
pub fn bind_source<W: Bindable>(
    element: &UIElement,
    supplier: impl Fn() -> W::Value + 'static,
) -> Option<Subscription> {
    let first = supplier();
    element.widget::<W>()?.set_value(first.clone(), true);
    let last = RefCell::new(first);
    Some(element.on(EventKind::Tick, move |event| {
        let next = supplier();
        let is_new = *last.borrow() != next;
        if let Some(widget) = event.current.widget::<W>().filter(|_| is_new) {
            last.replace(next.clone());
            widget.set_value(next, true);
        }
    }))
}

// ---- what the widgets are made with ----

/// The element a widget is in, which owns it.
#[derive(Default)]
pub(crate) struct Own(RefCell<WeakUIElement>);

impl Own {
    pub(crate) fn set(&self, element: &UIElement) {
        self.0.replace(element.downgrade());
    }

    /// `None` until [`Widget::init`].
    pub(crate) fn get(&self) -> Option<UIElement> {
        self.0.borrow().upgrade()
    }
}

/// A listener on `source` that is a method of `owner`'s widget, and holds `owner` weakly.
pub(crate) fn method<W: Widget>(
    owner: &UIElement,
    run: impl Fn(&W, &mut UIEvent) + 'static,
) -> impl Fn(&mut UIEvent) + 'static {
    let owner = owner.downgrade();
    move |event| {
        if let Some(owner) = owner.upgrade()
            && let Some(widget) = owner.widget::<W>()
        {
            run(widget, event);
        }
    }
}

/// `property.addListener` — runs `changed` when the engine has another value for one of `ids`.
fn watch<W: Widget>(element: &UIElement, ids: &'static [PropertyId], changed: fn(&W)) {
    let owner = element.downgrade();
    element.style_bag().add_listener(move |change| {
        if let StyleChange::Computed { property, .. } = change
            && ids.contains(&property)
            && let Some(owner) = owner.upgrade()
            && let Some(widget) = owner.widget::<W>()
        {
            changed(widget);
        }
    });
}

/// `setDisplay`.
pub(crate) fn set_displayed(element: &UIElement, is_displayed: bool) {
    let display = if is_displayed {
        Display::Flex
    } else {
        Display::None
    };
    element.layout().display(display);
}

/// `Style.getValueImmediate` of each type: what a style says as of now, even before the engine has run.
/// A property of another type is the zero of this one.
pub trait ReadStyle {
    /// The value itself.
    fn read(&self, id: PropertyId) -> Option<StyleValue>;

    /// Of a `float` property.
    fn float(&self, id: PropertyId) -> f32 {
        match self.read(id) {
            Some(StyleValue::Float(value)) => value,
            _ => 0.0,
        }
    }

    /// Of an `int` or a colour.
    fn int(&self, id: PropertyId) -> i32 {
        match self.read(id) {
            Some(StyleValue::Int(value) | StyleValue::Color(value)) => value,
            _ => 0,
        }
    }

    /// Of a `boolean`.
    fn flag(&self, id: PropertyId) -> bool {
        self.read(id) == Some(StyleValue::Bool(true))
    }

    /// Of a texture.
    fn texture(&self, id: PropertyId) -> Texture {
        match self.read(id) {
            Some(StyleValue::Texture(value)) => value,
            _ => Texture::default(),
        }
    }

    /// Of a component or an id.
    fn text(&self, id: PropertyId) -> String {
        match self.read(id) {
            Some(StyleValue::Text(value) | StyleValue::Identifier(value)) => value,
            _ => String::new(),
        }
    }

    /// Of an enum. The first constant for a property of another.
    fn keyword<T: StyleKeyword>(&self, id: PropertyId) -> T {
        let keyword = match self.read(id) {
            Some(StyleValue::Keyword(name)) => T::from_keyword(name),
            _ => None,
        };
        keyword.unwrap_or(T::VALUES[0])
    }
}

impl ReadStyle for UIElement {
    fn read(&self, id: PropertyId) -> Option<StyleValue> {
        self.style_bag().get_immediate(id)
    }
}

// ---- files and the inspector ----

/// A `@Configurable` field of `W`: a row that reads and writes it. `default` is what a new one has.
fn row<W: Widget, T: Serialize + DeserializeOwned + 'static>(
    element: &UIElement,
    (name, editor): (&str, Editor),
    default: T,
    get: impl Fn(&W) -> T + 'static,
    set: impl Fn(&W, T) + 'static,
) -> Configurator {
    let json = |value: T| to_value(value).unwrap_or_default();
    let (read, write) = (element.clone(), element.clone());
    let binding = Binding::new(
        move || read.widget::<W>().map_or(Value::Null, |own| json(get(own))),
        move |value| {
            if let (Some(own), Ok(value)) = (write.widget::<W>(), from_value(value)) {
                set(own, value);
            }
        },
    );
    ValueAccessor::widget(json(default), editor).create(name, binding, &Configurable::default())
}

/// A saved boolean. NBT has none, so a number that is not zero counts as true.
fn saved_flag(saved: &CompoundTag, name: &str) -> bool {
    let value = saved.get(name);
    let number = value.and_then(Value::as_f64);
    value
        .and_then(Value::as_bool)
        .unwrap_or(number.unwrap_or(0.0) != 0.0)
}

/// A saved string.
fn saved_text<'a>(saved: &'a CompoundTag, name: &str) -> &'a str {
    saved.get(name).and_then(Value::as_str).unwrap_or_default()
}

/// Elements to try things on, for the tests of this package.
#[cfg(test)]
pub(crate) mod fixture {
    use std::time::Instant;

    use glam::Vec2;

    use super::super::widget::{Modifiers, ModularUI, fixture::Kit};
    use super::*;

    /// A font whose every character is six wide, and seven when bold.
    #[derive(Clone, Default)]
    pub struct TestGame {
        pub clipboard: Rc<RefCell<String>>,
        pub sounds: Rc<Cell<usize>>,
        pub comma: bool,
        pub lang: Rc<Localization>,
        /// What [`Game::open_folder`] was asked for.
        pub opened: Rc<RefCell<Vec<PathBuf>>>,
        /// What the user picks next in [`Game::pick_folder`].
        pub picks: Rc<RefCell<Option<PathBuf>>>,
        /// Makes what [`Game::template`] has.
        pub templates: Rc<RefCell<Option<TemplateMaker>>>,
    }

    pub type TemplateMaker = Rc<dyn Fn(&str) -> Option<UI>>;

    impl Game for TestGame {
        fn text_width(&self, text: &str, style: &TextStyle) -> f32 {
            let one = if style.bold == Some(true) { 7.0 } else { 6.0 };
            text.chars().count() as f32 * one
        }

        fn localization(&self) -> Rc<Localization> {
            Rc::clone(&self.lang)
        }

        fn decimal_separator(&self) -> char {
            if self.comma { ',' } else { '.' }
        }

        fn clipboard(&self) -> String {
            self.clipboard.borrow().clone()
        }

        fn set_clipboard(&self, text: &str) {
            self.clipboard.replace(text.to_owned());
        }

        fn play_sound(&self, _: UISound) {
            self.sounds.set(self.sounds.get() + 1);
        }

        fn item_tooltips(&self, stack: &ItemStack) -> Vec<String> {
            vec![stack.id.clone()]
        }

        fn fluid(&self, stack: &FluidStack) -> Option<FluidInfo> {
            Some(FluidInfo {
                name: stack.id.clone(),
                temperature: 300,
                is_gas: false,
            })
        }

        fn first_item_of(&self, tag: &str) -> Option<String> {
            (tag == "c:gems").then(|| "minecraft:diamond".to_owned())
        }

        fn open_folder(&self, folder: &Path) {
            self.opened.borrow_mut().push(folder.to_owned());
        }

        fn pick_folder(&self, _: &str, _: &Path, picked: FolderPicked) {
            picked(self.picks.take());
        }

        fn template(&self, path: &str) -> Option<UI> {
            let make = self.templates.borrow().clone();
            make?(path)
        }
    }

    pub const NONE: Modifiers = Modifiers {
        shift: false,
        ctrl: false,
        alt: false,
    };
    pub const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..NONE
    };
    pub const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };

    /// A kit with every element of the package in it.
    pub struct Bench {
        pub kit: Kit,
        pub tools: Toolkit,
        pub game: TestGame,
    }

    impl Bench {
        pub fn new() -> Self {
            Self::with(TestGame::default())
        }

        pub fn with(game: TestGame) -> Self {
            let mut kit = Kit::new();
            let tools = Toolkit::new(kit.elements.properties(), game.clone());
            assert!(tools.register(&mut kit.elements));
            Self { kit, tools, game }
        }

        /// `element` on a screen of 200 by 100, at its top left.
        pub fn show(&self, element: &UIElement) -> ModularUI {
            let root = self.kit.element("root", "width: 100%; height: 100%");
            assert!(root.add_child(element));
            self.kit.run(&root, 200, 100, "")
        }

        /// The element an XML tag stands for.
        pub fn load(&self, xml: &str) -> UIElement {
            let tag = crate::utils::xml::Element::parse(xml).expect("XML");
            self.kit.loader().element(&tag).expect("a known element")
        }

        /// The same element, by way of a file.
        pub fn copy(&self, element: &UIElement) -> UIElement {
            self.kit.elements.copy(element)
        }
    }

    /// The widget of an element.
    #[track_caller]
    pub fn of<W: Widget>(element: &UIElement) -> &W {
        element.widget().expect("another widget")
    }

    /// A click of the left button.
    pub fn click(ui: &ModularUI, x: f32, y: f32) {
        let at = Vec2::new(x, y);
        ui.mouse_moved(at);
        ui.mouse_pressed(at, 0);
        ui.mouse_released(at, 0, Instant::now());
        ui.settle();
    }

    /// Presses at `from`, moves to `to`, and lets go there.
    pub fn drag(ui: &ModularUI, from: (f32, f32), to: (f32, f32)) {
        ui.mouse_moved(from.into());
        ui.mouse_pressed(from.into(), 0);
        ui.mouse_moved(to.into());
        ui.mouse_released(to.into(), 0, Instant::now());
        ui.settle();
    }

    pub fn wheel(ui: &ModularUI, x: f32, y: f32, delta: (f32, f32)) {
        ui.mouse_scrolled(Vec2::new(x, y), delta.into());
        ui.settle();
    }
}

#[cfg(test)]
mod tests {
    use super::controls::{BindableValue, Toggle};
    use super::fixture::{Bench, of};
    use super::*;
    use serde_json::json;

    #[test]
    fn every_element_can_be_made_saved_and_edited_by_its_name() {
        let bench = Bench::new();
        let names: Vec<_> = bench.kit.elements.names().map(str::to_owned).collect();
        assert_eq!(names.len(), 35, "{names:?}");
        for name in names {
            let element = bench.kit.elements.create(&name).unwrap();
            assert_eq!(*element.element_name(), *name);
            let saved = element.encode();
            assert_eq!(bench.kit.elements.decode(&saved).encode(), saved, "{name}");
            let mut group = crate::configurator::core::ConfiguratorGroup::default();
            crate::configurator::core::IConfigurable::build_configurator(&element, &mut group);
            assert!(!group.configurators.is_empty());

            // In a UI, all of them settle, and what has no room does not fail.
            let ui = bench.show(&element);
            assert!(ui.settle(), "{name}");
            ui.tick();
            element.layout().width(0.0).height(0.0);
            assert!(ui.frame(std::time::Instant::now()), "{name}");
            element.remove_self();

            // Nothing it holds holds it.
            let weak = element.downgrade();
            drop((element, group, ui));
            assert!(weak.upgrade().is_none(), "{name}");
        }
        assert!(!bench.tools.register(&mut Bench::new().kit.elements));
    }

    #[test]
    fn a_panel_that_was_closed_is_not_held_by_what_was_in_it() {
        use super::dialog::Dialog;
        use super::menu::Menu;
        use super::tag_editor::edit_tag;
        use super::text_field::TagField;
        use crate::gui::ui::util::MenuBuilder;
        use glam::Vec2;

        let bench = Bench::new();
        let field = bench.tools.element(TagField::new(&bench.tools));
        of::<TagField>(&field).set_value(json!({ "a": [1] }), false);
        let ui = bench.show(&field);
        let tools = &bench.tools;
        let notice = |text: &str| Dialog::notice(tools, "title", text);
        let panels = [
            Dialog::text(tools, "title", "text", |_| true, |_| {}),
            Dialog::check(tools, "title", "info", |_| {}),
            Dialog::passing_notice(tools, "info", 1.0),
            notice("info"),
        ];
        let mut gone = Vec::new();
        for panel in panels {
            of::<Dialog>(&panel).show(ui.root());
            ui.settle();
            ui.frame(std::time::Instant::now());
            gone.extend(panel.flatten().iter().map(UIElement::downgrade));
            of::<Dialog>(&panel).close();
        }
        let window = edit_tag(tools, &field).unwrap();
        ui.settle();
        gone.extend(window.flatten().iter().map(UIElement::downgrade));
        of::<Dialog>(&window).close();
        drop(window);
        let mut menu = MenuBuilder::default();
        menu.branch("more", |more| {
            more.leaf("one", || {});
        });
        let menu = Menu::open(tools, &ui, &menu.build(), Vec2::ZERO).unwrap();
        ui.settle();
        ui.mouse_moved(Vec2::splat(8.0));
        assert!(of::<Menu>(&menu).opened().is_some());
        gone.extend(menu.flatten().iter().map(UIElement::downgrade));
        of::<Menu>(&menu).close();
        drop(menu);
        // The engine lets go of an animation in the frame after.
        ui.frame(std::time::Instant::now());
        ui.settle();
        let held: Vec<_> = gone.iter().filter_map(WeakUIElement::upgrade).collect();
        assert_eq!(held, []);
    }

    #[test]
    fn a_listener_hears_of_changes_until_it_unsubscribes() {
        let value = Bound::new(1);
        let heard: Rc<RefCell<Vec<(char, i32)>>> = Rc::default();
        let listen = |name: char| {
            let heard = Rc::clone(&heard);
            value.on_change(move |value| heard.borrow_mut().push((name, *value)))
        };
        let (mut a, _b) = (listen('a'), listen('b'));
        assert!(!value.replace(1), "the same");
        assert!(value.replace(2));
        assert_eq!(heard.take(), [], "not told yet");
        value.notify();
        assert_eq!(heard.take(), [('a', 2), ('b', 2)]);
        a.unsubscribe();
        value.notify();
        assert_eq!(heard.take(), [('b', 2)]);
    }

    #[test]
    fn a_source_is_followed_and_does_not_undo_what_the_user_did() {
        let bench = Bench::new();
        let element = bench.tools.element(Toggle::new(&bench.tools));
        let source = Rc::new(Cell::new(true));
        let supplier = Rc::clone(&source);
        assert!(bind_source::<BindableValue>(&element, || json!(1)).is_none());
        let bound = bind_source::<Toggle>(&element, move || supplier.get());
        let ui = bench.show(&element);
        let toggle = of::<Toggle>(&element);
        assert!(toggle.value());
        toggle.set_value(false, true);
        ui.tick();
        assert!(!toggle.value(), "the source is what it was");
        source.set(false);
        ui.tick();
        source.set(true);
        ui.tick();
        assert!(toggle.value());
        bound.unwrap().unsubscribe();
        source.set(false);
        ui.tick();
        assert!(toggle.value());
    }
}
