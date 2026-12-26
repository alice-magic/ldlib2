# UI

Java: `com.lowdragmc.lowdraglib2.gui`. Rust: [`crates/ldlib2/src/gui`](../crates/ldlib2/src/gui/mod.rs).

A UI is a tree of [`UIElement`](../crates/ldlib2/src/gui/ui/widget.rs)s, styled by LSS, laid out by
[`taffy`](https://docs.rs/taffy) (flexbox and grid), and run by a `ModularUI`. The crate has no graphics device: a
frame ends in a `DrawList` of vertices and draw calls that a host hands to the game.

![A UI made of the built-in elements](docs/images/ui-gallery.png)
<!-- ui-gallery.png: one screen with a button, toggle, switch, slider, text field, selector, progress bar and item slot, no theme -->

- [What you need to know first](#what-you-need-to-know-first)
- [A UI from XML](#a-ui-from-xml) · [A UI from code](#a-ui-from-code)
- [UIElement](#uielement) · [Your own widget](#your-own-widget) · [Events](#events)
- [Layout](#layout) · [Stylesheets (LSS)](#stylesheets-lss) · [Animation](#animation)
- [Elements](#elements) · [Textures](#textures)
- [Templates](#templates) · [Screens, HUDs and windows](#screens-huds-and-windows) · [Menus](#menus-server-and-client) · [Values between two sides](#values-between-two-sides)
- [What is not here](#what-is-not-here)

## What you need to know first

| Topic | Rule |
|---|---|
| Handles | `UIElement`, `ModularUI`, `StyleBag` and `Stylesheet` are handles. `clone()` is the same object. |
| Leaks | Children are held strongly, parents weakly. A listener that needs *another* element should hold a `WeakUIElement` (`element.downgrade()`). Its own element is `event.current`. |
| Threads | Everything is `Rc`. A UI lives on one thread. |
| Casting | `element.widget::<Button>()` is Java's cast. `None` when it is another widget. |
| Text | A `&str` given to `set_text` is a **translation key**. For literal text use `Text::literal("…")`. |
| Listeners | `on(..)` returns a `Subscription`. Dropping it does **not** unsubscribe; call `unsubscribe()`. |
| Time | Nothing reads the clock. `frame(now)` and `tick()` are called by whoever runs the UI. |
| The game | Text widths, translations, clipboard, sounds, registries come from the [`Game`](../crates/ldlib2/src/gui/ui/elements/mod.rs) trait. `()` implements it with none of that, and then every text is 0 wide. |

### Who calls it

| You have | Use | Java |
|---|---|---|
| A client | `Client::load_ui(xml)`, `Client::open_screen(ui, now)` in [`client/mod.rs`](../crates/ldlib2/src/client/mod.rs). `client.kit` is the `Toolkit` | `ClientProxy`, `ModularUIScreen` |
| A test | `Stage` in [`uitest/game.rs`](../crates/ldlib2/src/uitest/game.rs): `stage.load(xml)`, `stage.tools` | — |
| Neither | `Toolkit::new(&properties, game)`, then `Toolkit::register(&mut elements)` | `LDLib2Registries.UI_ELEMENTS` |

The examples here use `Stage`, because it runs anywhere. In a mod, `client.kit` takes the place of `stage.tools` and
`client.load_ui` that of `stage.load`.

> **Limit.** `Client` asks for a `ClientHost`. At commit `1f3b349` the `mod-ldlib2` crate implements no host: its
> `register` is empty. What it has to implement is listed in the header of
> [`client/mod.rs`](../crates/ldlib2/src/client/mod.rs). See [horizon-mod.md](horizon-mod.md).

## A UI from XML

```rust
use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use ldlib2::gui::ui::elements::controls::Button;
use ldlib2::gui::ui::widget::ModularUI;
use ldlib2::math::Size;
use ldlib2::uitest::{HarnessGame, Stage};

let stage = Stage::new(HarnessGame::default());
let ui = stage
    .load(
        r#"<ui>
            <style>
                .panel { padding-all: 6; gap-all: 4; background: #ff202020; }
                button { height: 14; }
            </style>
            <root class="panel" style="width: 120; height: 60">
                <text>Hello</text>
                <button id="go" text="gui.done"/>
            </root>
        </ui>"#,
    )
    .unwrap();

let clicks = Rc::new(Cell::new(0));
let counted = Rc::clone(&clicks);
let button = ui.root.find("go").unwrap();
button.widget::<Button>().unwrap().on_click(move |_| counted.set(counted.get() + 1));

// What a client does for you.
let now = Instant::now();
let running = ModularUI::new(ui, now);
running.init(Size::of(200, 100));
running.frame(now);
let middle = button.position() + button.size() / 2.0;
running.mouse_pressed(middle, 0);
running.mouse_released(middle, 0, now);
assert_eq!(clicks.get(), 1);
```

The document has one `<root>` and any number of `<style>` and `<stylesheet location="…"/>` beside it.

| On every element | |
|---|---|
| Attributes | `id`, `class` (split on spaces), `style` (inline LSS), `visible`, `active`, `focusable` |
| `<style>…</style>`, `<stylesheet location=""/>` | A stylesheet for this element and what is in it |
| `<internal index="0">` | Loads into the widget's own n-th part |
| Any other tag | A child, by its registered name. **A name nobody registered is skipped without an error.** |

Per-element attributes are in the [element table](#elements). A file that says `<!DOCTYPE` is refused
([`utils/xml.rs`](../crates/ldlib2/src/utils/xml.rs)).

## A UI from code

```rust
use ldlib2::gui::ui::elements::controls::Button;
use ldlib2::gui::ui::elements::text::{Text, TextElement};
use ldlib2::gui::ui::style::values::{Length, Texture};
use ldlib2::gui::ui::widget::{Plain, UI};
use ldlib2::uitest::{HarnessGame, Stage};

let kit = Stage::new(HarnessGame::default()).tools;

let root = kit.element(Plain); // `new UIElement()`
root.layout().width(120.0).height(Length::Percent(50.0)).padding_all(6.0).gap_all(4.0);
root.style().set_background(Texture::fill(0xff20_2020_u32 as i32));

let title = TextElement::new(&kit);
title.set_text(Text::literal("Hello"));
let button = Button::new(&kit);
button.set_text("gui.done");

root.add_child(&kit.element(title));
root.add_child(&kit.element(button));
let ui = UI::new(root, Vec::new());
assert_eq!(ui.root.children().len(), 2);
```

There is no `.dsl.kt` equivalent and no builder type. Setters return `&Self` and chain.

## UIElement

[`gui/ui/widget.rs`](../crates/ldlib2/src/gui/ui/widget.rs). Java's `UIElement` is two types here: `UIElement`, one
struct for every element, and the trait `Widget` for what a subclass adds.

| Task | Rust | Java |
|---|---|---|
| Tree | `add_child`, `add_child_at`, `remove_child`, `remove_self`, `clear_children`, `clear_external_children`, `reorder_children` | same names |
| Look up | `parent`, `children`, `ancestors`, `path`, `flatten`, `select(".a > b")`, `find("id")` | `getStructurePath`, `selfAndAllChildren`, `select`, `selectId` |
| Identity | `set_id`, `add_class`, `remove_class`, `has_class`, `set_classes` | same |
| State | `set_visible`, `set_active`, `set_focusable`, `set_allow_hit_test`, `is_displayed` | same |
| Style | `style()`, `layout()`, `style().lss("name", "value")`, `add_local_stylesheet` | `style(..)`, `layout(..)`, `lss`, `addLocalStylesheet` |
| Geometry | `location` (in the parent), `position` (in the UI), `size`, `content_position`, `content_size`, `rect`, `to_local`, `local_to_world` | `getLayoutX`, `getPositionX`, `getSizeWidth`, `getContentX`, … |
| Focus, drag | `focus`, `blur`, `is_focused`, `set_enforce_focus`, `start_drag` | same |
| Save | `encode`/`ElementRegistry::decode`, `save`/`load`, `save_own_state`/`load_own_state` | `CODEC`, `serializeNBT`, `snapshotOwnState` |
| Another side | `add_sync_value`, `add_rpc_event`, `on_message`, `send_message`, `on_server` | same, `addServerEventListener` |

`add_child` returns `false` and changes nothing when the child is already there, when it would contain itself, or when
the tree would be deeper than `MAX_DEPTH` (128). Java throws.

Not here: `getServerEventListeners`, element lookups by id prefix, suffix, regex or type (filter
`ModularUI::elements()`), `ModularUI.active()` (use `element.ui()`).

## Your own widget

Implement `Widget`. Only `element_name` is required. `init` is the constructor: children added there become internal
parts, and styles set there become defaults that a stylesheet can override.

```rust
use std::cell::Cell;

use ldlib2::gui::ui::elements::text::{Text, TextElement};
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::widget::{EventKind, UIElement, Widget};
use ldlib2::uitest::{HarnessGame, Stage};
use ldlib2::utils::xml::Element;

struct Counter {
    label: UIElement,
    count: Cell<i32>,
}

impl Counter {
    fn new(kit: &Toolkit) -> Self {
        Self { label: kit.element(TextElement::new(kit)), count: Cell::new(0) }
    }

    fn set(&self, count: i32) {
        self.count.set(count);
        if let Some(label) = self.label.widget::<TextElement>() {
            label.set_text(Text::literal(count.to_string()));
        }
    }
}

impl Widget for Counter {
    fn element_name(&self) -> &str {
        "counter"
    }

    fn init(&self, element: &UIElement) {
        element.layout().width(40.0).height(12.0);
        element.add_child(&self.label);
        self.set(0);
        element.on(EventKind::MouseDown, |event| {
            if let Some(own) = event.current.widget::<Counter>() {
                own.set(own.count.get() + 1);
            }
        });
    }

    fn load_xml(&self, _: &UIElement, xml: &Element) {
        if let Some(start) = xml.get_as("start") {
            self.set(start);
        }
    }
}

let mut stage = Stage::new(HarnessGame::default());
let kit = stage.tools.clone();
assert!(stage.elements.register(move || Counter::new(&kit)));

let ui = stage.load(r#"<ui><root><counter id="c" start="3"/></root></ui>"#).unwrap();
let counter = ui.root.find("c").unwrap();
assert_eq!(counter.widget::<Counter>().unwrap().count.get(), 3);
```

| In the Java class | Here |
|---|---|
| fields | struct fields, in cells where they change |
| constructor | `init` |
| `onAdded`, `onRemoved`, `onLayoutChanged`, `screenTick` | a listener for `Added`, `Removed`, `LayoutChanged`, `Tick` |
| `drawBackgroundAdditional`, `drawContents` | `Painter::add::<W>(..)` in [`client/paint.rs`](../crates/ldlib2/src/client/paint.rs). A widget does not draw itself |
| overriding `drawContents`/`isIntersectWithPoint` | also declare it in `overrides()`, or culling may skip it |
| `Style` subclass | `style_groups()`; properties are registered with `PropertyRegistry::register` |
| `serializeNBT`, `loadXml`, `additionalConfigurators` | `save`/`load`, `load_xml`/`load_xml_child`, `build_configurator` |

## Events

`EventKind` has every entry of Java's `UIEvents`. An event goes from the root down to its target (*capture*), is at the
target, and goes back up (*bubble*).

| Kinds | Capture | Bubble |
|---|---|---|
| `MouseDown` `MouseUp` `Click` `DoubleClick` `MouseMove` `MouseWheel` `DragUpdate` `DragPerform` `FocusIn` `FocusOut` `KeyDown` `KeyUp` `FileDrop` | yes | yes |
| `MouseEnter` `MouseLeave` `DragEnter` `DragLeave` `DragSourceUpdate` `DragEnd` `Focus` `Blur` | yes | no |
| `ExecuteCommand` | no | yes |
| `CharTyped` `HoverTooltips` `ValidateCommand` `LayoutChanged` `StyleChanged` `Added` `Removed` `UiChanged` `Tick` | no | no |

| Method of `UIEvent` | Effect |
|---|---|
| `stop_propagation()` | No other element gets it. This one's other listeners do |
| `stop_immediate_propagation()` | No other listener gets it. Also Java's `stopLaterPropagation` |
| `leave_to_game()` | Stops it, and tells the host the game should act on it |

- `on` listens at the target and on the way up, `on_capture` on the way down. The **latest** listener is called first.
- `Button::on_click` fires on `MouseDown` of the left button, not on `Click`, as in Java. A second call replaces the
  first handler.
- `event.command` is one of `copy`, `cut`, `paste`, `duplicate`, `select-all`, `undo`, `redo`, `find`, `save`. Stop
  `ValidateCommand` to say that you run it, and then handle `ExecuteCommand`.
- For drags: `element.start_drag(Drag::new(payload, texture))`, and at the target
  `event.drag.as_ref().and_then(|drag| drag.object::<T>())`.

## Layout

The initial `display` is `flex` with `flex-direction: column`. Lengths are `10`, `10px`, `50%` or `auto`.

| Group | Properties |
|---|---|
| Display | `display` (`flex` `block` `grid` `none`), `position` (`relative` `absolute`), `left` `top` `right` `bottom`, `overflow` (`visible` `hidden` `scroll`), `layout-direction` ⚠ |
| Flex | `flex`, `flex-basis`, `flex-grow`, `flex-shrink`, `flex-direction`, `flex-wrap` |
| Size | `width`, `height`, `min-width`, `min-height`, `max-width`, `max-height`, `aspect-rate` |
| Edges | `margin`, `margin-{left,top,right,bottom,vertical,horizontal,all}`, the same for `padding`; `gap`, `gap-row`, `gap-column`, `gap-all` |
| Align | `align-items`, `align-self`, `align-content`, `justify-items`, `justify-self`, `justify-content` |
| Grid | `grid-template-rows`, `grid-template-columns`, `grid-template-areas`, `grid-auto-rows`, `grid-auto-columns`, `grid-auto-flow`, `grid-row`, `grid-column` |

From code, `element.layout()` has a typed setter for each. Lengths take an `f32` or a `Length`. The enum setters take
`taffy` types, and `ldlib2` does not re-export `taffy`: depend on `taffy = "0.9"`, or set them as text:

```rust
use ldlib2::gui::ui::widget::Plain;
use ldlib2::uitest::{HarnessGame, Stage};

let row = Stage::new(HarnessGame::default()).tools.element(Plain);
assert!(row.layout().lss("flex-direction", "row"));
assert!(!row.layout().lss("flex-direction", "sideways-ish"), "false when it is not understood");
```

> ⚠ **Parsed, and then ignored.** taffy 0.9 has no layout direction and no intrinsic sizes for boxes. So
> `layout-direction: rtl` does nothing, and `min-content`, `max-content`, `fit-content` and `stretch` as a width or
> height act like `auto`. They work for grid tracks. Neither gives an error or a warning.

## Stylesheets (LSS)

[`gui/ui/style`](../crates/ldlib2/src/gui/ui/style/mod.rs). There are 136 built-in properties, in one table in
[`properties.rs`](../crates/ldlib2/src/gui/ui/style/properties.rs), with the names Java has.

```css
/* element, .class, #id, :state, *, :not(), descendant and > child */
button.primary:hover > text { text-color: #ffd700; }
#panel .row { gap-all: 2; background: rect(#ff303030, 3); }
```

```rust
use ldlib2::gui::ui::style::engine::{LssWarning, Stylesheet};
use ldlib2::gui::ui::style::properties::PropertyRegistry;

let registry = PropertyRegistry::with_builtins();
let sheet = Stylesheet::parse(&registry, ".a { width: 10; colour: red; }");
assert_eq!(sheet.rules().len(), 1);
assert_eq!(sheet.warnings(), [LssWarning::Property("colour".into())]);
```

A sheet always parses. What could not be used is in `warnings()`, and **nothing prints it**.

### Which value wins

Origin first, then specificity, then order.

| `StyleOrigin`, weakest first | From |
|---|---|
| `Default` | the widget itself |
| `Stylesheet` | a sheet |
| `User` | a user sheet |
| `Inline` | `style="…"`, `element.style()`, `element.layout()` |
| `Animation` | a running animation |
| `Important` | what a widget works out for itself, such as how far it is scrolled. Code only |

Specificity is a sum: element 1, class or state 10, id 100, `:not()` 1000.

### Where it is not CSS

Kept from Java, because shipped sheets rely on it:

- After one `>`, every later combinator is a child combinator: `a > b c` means `a > b > c`.
- `a + b` is read as `a b`.
- A state needs something in front of it. `:not(:disabled)` is about an element *named* `disabled`, so it is always
  true. `a:not(b):focus` matches nothing; write `a:focus:not(b)`.
- A malformed value still wins the cascade, and the property is then as if never set.
- **There is no `!important`.** `width: 10 !important` is a malformed value, so it *unsets* the width.

### Built-in sheets and themes

`Client::reload` reads every `lss/*.lss` there is into the `StylesheetManager`. `<stylesheet location="ns:lss/x.lss"/>`
names one. `StylesheetManager::theme("dusk")` gives `ldlib2:lss/dusk`, which is all sheets of that path merged.

> **Limit.** `StylesheetManager::THEMES` lists ten themes (`gdp` `ore` `mc` `modern` `dusk` `carbon` `mint` `plum`
> `paper` `latte`). Only `dusk.lss` is in this repository, in `crates/ldlib2-mod/assets/ldlib2/lss`, with the images it
> names under `crates/ldlib2-mod/assets/ldlib2/textures/gui`. The others have to come from a resource pack.

![The same screen with the dusk theme](docs/images/ui-theme-dusk.png)
<!-- ui-theme-dusk.png: the screen of ui-gallery.png with dusk.lss applied -->

## Animation

A transition is a property, as in CSS: `transition: opacity 0.3 QUAD_OUT 0.1` (property, seconds, ease, delay; several
between commas). Key frames are made from code:

```rust
use std::time::{Duration, Instant};

use ldlib2::gui::ui::style::animation::StyleAnimation;
use ldlib2::gui::ui::style::properties::PropertyRegistry;
use ldlib2::gui::ui::style::values::StyleValue;
use ldlib2::gui::ui::widget::ModularUI;
use ldlib2::math::{Eases, Size};
use ldlib2::uitest::{HarnessGame, Stage};
use ldlib2::utils::animation::Animation;

let stage = Stage::new(HarnessGame::default());
let ui = stage.load(r#"<ui><root style="width: 10; height: 10"/></ui>"#).unwrap();
let start = Instant::now();
let ui = ModularUI::new(ui, start);
ui.init(Size::of(100, 100));
ui.frame(start);

let timing = Animation { duration: 1.0, delay: 0.0, ease: Eases::LINEAR };
let _running = StyleAnimation::new(timing)
    .target(ui.root().style_bag())
    .frames(PropertyRegistry::OPACITY, [(0.0, StyleValue::Float(0.0)), (1.0, StyleValue::Float(1.0))])
    .on_finished(|_| println!("done"))
    .start(ui.animations());

ui.frame(start);
ui.frame(start + Duration::from_millis(500));
assert!((ui.root().style().opacity() - 0.5).abs() < 0.05);
```

`start` returns a `Subscription`; `unsubscribe()` cancels. `StyleAnimation.select(String)` is gone: use
`ui.select(selector)` and `target` each.

## Elements

`Toolkit::register` makes **34** elements known. `ElementRegistry::new` already has `element`, so a file can name
**35**, the same 35 names Java registers. They stand for the 32 pages of the original documentation: `slider`,
`scroller` and `split-view` are registered once for each axis.

**PORTED** 22 · **PARTIAL** 10 · **MISSING** 0. *Partial* means that something the Java page documents cannot be done,
or is left to the host.

| XML name | Java | Rust (under `gui/ui/elements/`) | Status | XML attributes, and what is different |
|---|---|---|---|---|
| `element` | `UIElement` | `Plain`, in `../widget.rs` | PARTIAL | `layout-direction` and intrinsic sizes are [ignored](#layout) |
| `bindable-value` | `BindableValue` | `controls::BindableValue` | PORTED | Holds a `serde_json::Value`. In code use `Bound<T>` |
| `button` | `Button` | `controls::Button` | PORTED | `text`. `addPreIcon`/`addPostIcon` → `add_icon(icon, before)`, `noText` → `show_text(false)`, `setOnServerClick` → `on_server(EventKind::MouseDown, ..)` |
| `code-editor` | `CodeEditor` | `text_area::TextArea::code_editor` | PORTED | Content is text. `Language::{JAVASCRIPT, LSS, XML, TAG}`. A token type is a function, not a regex. No folding in the editor, as in Java |
| `color-selector` | `ColorSelector` | `color::ColorSelector` | PARTIAL | **The square and the two bars are not drawn.** `gradient(part)` says what belongs there, and the default `Painter` does not use it. Picking, typing and dragging work |
| `fluid-slot` | `FluidSlot` | `stacks::FluidSlot` | PARTIAL | `capacity`, `allow-xei-lookup`, `fluid`, `amount`. No `bind(IFluidHandler, int)`: use `bind_source` or a sync binding. No `xei*`. `allowClickFilled`/`Drained` → decide in `on_container` |
| `graph-view` | `GraphView` | `graph_view::GraphView` | PORTED | Children go into `content`. Not the node graph canvas: that is [`GraphCanvas`](nodegraph.md#the-canvas) |
| `inspector` | `Inspector` | `inspector::Inspector` | PORTED | `setHistoryStack` → `on_record`. Call `set_editor(configurator::ui::maker())` for the full set of editors. See [configurable.md](configurable.md) |
| `inventory-slots` | `InventorySlots` | `slots::InventorySlots` | PORTED | Has to be told the inventory: `bind(&player.inventory())` |
| `item-slot` | `ItemSlot` | `stacks::ItemSlot` | PARTIAL | `item` or `tag`, `count`, `allow-xei-lookup`. No `xeiPhantom`, `xeiRecipeIngredient`, `xeiRecipeSlot`. A viewer reads `lookup()` and writes with `set_value` |
| `label` | `Label` | `text::TextElement::label` | PORTED | Content is text, with `<br/>`, `<lang key=""/>`, `<style>` |
| `progress-bar` | `ProgressBar` | `range::ProgressBar` | PORTED | `min-value`, `max-value`, `value`, `text`. Moves once a tick: `show_between_ticks(partial)` smooths it, and the default `Painter` does not call it |
| `scene` | `Scene` | `scene::Scene` | PARTIAL | Camera, picking and marks are here. No `useCacheBuffer`, render hooks, `tickWorld`, particles or release calls; blocks are drawn by the host from a [`ScenePass`](../crates/ldlib2/src/client/scene.rs). **Without `set_shapes` a block is hit as a whole cube** |
| `scroller-view` | `ScrollerView` | `scroll::ScrollerView` | PORTED | `addScrollViewChild` → `container.add_child` |
| `scroller-horizontal` `scroller-vertical` | `Scroller` | `range::RangeBar::scroller(kit, axis)` | PORTED | `min-value`, `max-value`, `value` |
| `search-component` | `SearchComponent` | `selector::Selector::search` | PARTIAL | No `setSearchOnServer`. The search runs on a thread and must be `Send + Sync`; candidates are JSON values |
| `selector` | `Selector` | `selector::Selector::new` | PORTED | `default-value`, `<candidate>`. Candidates are `serde_json::Value`s |
| `slider-horizontal` `slider-vertical` | `Slider` | `range::RangeBar::slider(kit, axis)` | PORTED | `min-value`, `max-value`, `value` |
| `split-view-horizontal` `split-view-vertical` | `SplitView` | `container::SplitView` | PORTED | `percentage`, `<first>`, `<second>`. The resize arrows are `icon()`, for the host to draw |
| `structured-tag-editor` | `StructuredTagEditor` | `tag_editor::StructuredTagEditor` | PARTIAL | A tag is JSON: 7 kinds and not 13. `byte` to `long` are one integer kind, and typed arrays are lists |
| `switch` | `Switch` | `controls::Switch` | PORTED | `is-on` |
| `tab` | `Tab` | `container::Tab` | PORTED | `text`, `<tab-content>`. `Tab.removeSelf` → `TabView::remove_tab` |
| `tab-view` | `TabView` | `container::TabView` | PORTED | Children have to be `<tab>`; others are dropped |
| `tag-field` | `TagField` | `text_field::TagField` | PARTIAL | Shows JSON, not SNBT. The width of a number (`1b`, `1s`) is not kept |
| `template` | `UITemplateElement` | `template::UITemplateElement` | PORTED | `path`. Empty until the host answers `Game::template` |
| `text` | `TextElement` | `text::TextElement::new` | PORTED | Content as for `label` |
| `text-area` | `TextArea` | `text_area::TextArea::new` | PORTED | Content is text. Lines scroll and do not wrap, as in Java |
| `text-field` | `TextField` | `text_field::TextField` | PARTIAL | `mode`, `value`, `regex-validator`. **The regex is kept and not applied**: there is no regex engine. Give `set_text_validator` a closure. The `setNumbersOnly…` family is `set_mode(FieldMode::number(kind, min, max))` |
| `toggle` | `Toggle` | `controls::Toggle` | PORTED | `text`, `is-on`. Only the box is clicked, not the label |
| `toggle-group` | `ToggleGroupElement` | `controls::ToggleGroupElement` | PORTED | Groups the toggles **directly** in it |
| `tree-list` | `TreeList` | `tree_list::TreeList<N>` | PORTED | Generic over `ITreeNode`; from XML a tree of JSON values |
| `virtual-scroller-view` | `VirtualScrollerView` | `scroll::ScrollerView::virtual_rows` | PARTIAL | `setItems` and `setItemUIProvider` → `set_rows(count, make)`; call it again to refresh. No `setBeforeMountItems` |

Not in the registry, made from code only: `Menu`, `Dialog`, `FileBrowser` (`file_dialog(..)`), `ItemLibraryPanel`.

> Also left to the host by the default `Painter`: the resize arrows of `Dialog::resize_icon` and
> `ItemLibraryPanel::resize_icon`. Tooltips are data, `ModularUI::tooltips()`.

### Values

Anything with a value implements `Bindable`:

```rust
use std::cell::Cell;
use std::rc::Rc;

use ldlib2::gui::ui::elements::range::RangeBar;
use ldlib2::gui::ui::elements::{bind_source, Bindable};
use ldlib2::gui::ui::style::values::StyleValue;
use ldlib2::gui::ui::style::properties::PropertyRegistry;
use ldlib2::gui::ui::elements::keywords::Axis;
use ldlib2::uitest::{HarnessGame, Stage};

let kit = Stage::new(HarnessGame::default()).tools;
let slider = kit.element(RangeBar::slider(&kit, Axis::Horizontal));
let own = slider.widget::<RangeBar>().unwrap();
own.set_range(0.0, 10.0);
slider.style().set(PropertyRegistry::SLIDER_STEP, StyleValue::Float(0.25));

let heard = Rc::new(Cell::new(0.0));
let told = Rc::clone(&heard);
own.on_change(move |value| told.set(*value));
own.set_value(99.0, true); // `true` tells the listeners
assert_eq!((own.value(), heard.get()), (10.0, 10.0));

// `bindDataSource(SupplierDataSource.of(..))`: asked now and in every tick.
assert!(bind_source::<RangeBar>(&slider, || 4.0).is_some());
assert_eq!(own.value(), 4.0);
```

### Long lists, menus and dialogs

```rust
use std::rc::Rc;

use ldlib2::gui::ui::elements::dialog::Dialog;
use ldlib2::gui::ui::elements::menu::Menu;
use ldlib2::gui::ui::elements::scroll::ScrollerView;
use ldlib2::gui::ui::elements::text::Text;
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::util::MenuBuilder;
use ldlib2::gui::ui::widget::{ModularUI, UIElement};
use glam::Vec2;

/// Only the rows near the window have an element.
fn long_list(kit: &Toolkit, names: Rc<[String]>) -> UIElement {
    let list = kit.element(ScrollerView::virtual_rows(kit));
    let rows = kit.clone();
    if let Some(view) = list.widget::<ScrollerView>() {
        view.set_rows(names.len(), move |index| rows.text_row(Text::literal(&*names[index])));
    }
    list
}

fn context_menu(kit: &Toolkit, ui: &ModularUI, at: Vec2) -> Option<UIElement> {
    let mut menu = MenuBuilder::default();
    menu.leaf("menu.copy", || println!("copy"));
    menu.cross_line();
    menu.branch("menu.more", |more| {
        more.leaf("menu.delete", || println!("delete"));
    });
    Menu::open(kit, ui, &menu.build(), at)
}

/// The ready-made dialogs return the element. Showing it is a second step.
fn ask(kit: &Toolkit, over: &UIElement) -> bool {
    let dialog = Dialog::check(kit, "dialog.title", "dialog.sure", |yes| println!("{yes}"));
    dialog.widget::<Dialog>().is_some_and(|own| own.show(over))
}
```

## Textures

[`gui/texture.rs`](../crates/ldlib2/src/gui/texture.rs) and
[`style/values.rs`](../crates/ldlib2/src/gui/ui/style/values.rs). `IGuiTexture` is two things here:

- `Texture`: data, a `TextureShape` with a colour and a transform. It can be parsed, compared, interpolated and saved.
  It is what a style property holds.
- `GuiTexture`: a trait with `draw(context, position, size)`. `Texture` implements it, and so does any closure
  `Fn(&mut GuiContext, Vec2, Vec2)`.

> **The limit that will catch you.** `background`, `overlay` and every other texture property take a `Texture`. An
> `AnimationTexture`, a `TextTexture`, a `StackTexture` or a closure is only a `GuiTexture`, so **it cannot be a
> background**. In Java any `IGuiTexture` can. Draw them from a [`Painter`](#your-own-widget) entry with
> `context.draw_texture(..)`, or use `item-slot` and `text` elements.

The 14 pages of the original: **PORTED** 9 · **PARTIAL** 5 · **MISSING** 0.

| Java | LSS | Rust | Status | Notes |
|---|---|---|---|---|
| *(page `lss`)* | — | `Texture::parse`, `Display` writes it back | PORTED | `None` for what is malformed. At most 32 parentheses deep |
| `SpriteTexture` | `sprite(location, x, y, w, h, left, top, right, bottom, color, wrap)` | `TextureShape::Sprite` | PORTED | `getImageSize` → `GuiHost::image_size` |
| `VanillaSpriteTexture` | `vanilla-sprite(location)` | `TextureShape::VanillaSprite` | PORTED | `SpriteScaling::parse` reads the `.mcmeta` |
| `ColorRectTexture` | a colour: `#rgb`, `#rrggbb`, `#aarrggbb`, `rgb()`, `rgba()` | `Texture::fill(argb)` | PORTED | |
| `ColorBorderTexture` | `border(width, color)` | `TextureShape::Border` | PORTED | |
| `SDFRectTexture` | `sdf(color, radius, stroke, border color)` | `TextureShape::Sdf` | PORTED | The first radius is the corner **down left** |
| `RectTexture` | `rect(color, radius, stroke, border color, segments)` | `TextureShape::Rect` | PORTED | The first radius is the corner **up left**. At most 256 segments |
| `TextTexture` | none, as in Java | `TextTexture` | PARTIAL | `new` is Java's `raw`: it does not translate. No `Supplier`. Not a background |
| `AnimationTexture` | none, as in Java | `AnimationTexture` | PARTIAL | `frame_at(tick)` goes by the game's clock. Not a background |
| `ItemStackTexture` | none, as in Java | `StackTexture` with `Stacks::Items` | PARTIAL | Not a background |
| `FluidStackTexture` | none, as in Java | `StackTexture` with `Stacks::Fluids` | PARTIAL | Not a background |
| `GuiTextureGroup` | `group(texture, …)` | `TextureShape::Group` | PORTED | |
| `ShaderTexture` | `shader(location)` | `TextureShape::Shader` | PARTIAL | Names a shader. Its uniforms are a `ShaderHolder` in the client's [`ShaderLibrary`](../crates/ldlib2/src/client/shader.rs), one per shader and not per texture. Compiling is the host's |
| `UIResourceTexture` | `built-in(name)`, `file(path)` | `TextureShape::Resource` | PORTED | Looked up with `GuiHost::resource` |

After any of them: `scale(..)`, `rotate(..)`, `translate(..)`, `color(..)` and, for a sprite, the wrap mode. There are
also `empty` and `icon(name)`; `Icons::names()` lists the icons.

```rust
use ldlib2::gui::ui::style::values::{Texture, TextureShape};

let icon = Texture::parse("sprite(ldlib2:textures/gui/down.png) scale(0.6) color(#ddd)").unwrap();
assert!(matches!(icon.shape, TextureShape::Sprite { .. }));
assert!(Texture::parse("sprite(").is_none());
```

## Templates

| | Made by | Load it with | Java |
|---|---|---|---|
| XML | hand | `Client::load_ui`, `UI::from_xml` | `UI.of(xml)` |
| `UITemplate` | the UI editor, or `UITemplate::of(&root, sheets)` | `template.create_ui(&elements, &sheets)` | `UITemplate`, `UIResource` |

A `UITemplate` is a serde type: `data`, `builtin_styles`, `stylesheets`, `hud`. `<template path="built-in(…)"/>` puts
one into another UI. Its text form cannot be read again past **42 nested elements**, because `serde_json` stops at 128
levels ([`template.rs`](../crates/ldlib2/src/gui/ui/template.rs)). The `CreateUI` event is gone: change what
`create_ui` returns.

```rust
use ldlib2::gui::ui::template::UITemplate;
use ldlib2::uitest::{HarnessGame, Stage};

let stage = Stage::new(HarnessGame::default());
let ui = stage.load(r#"<ui><root><button id="ok" text="gui.ok"/></root></ui>"#).unwrap();
let text = serde_json::to_string(&UITemplate::of(&ui.root, Vec::new())).unwrap();

let template: UITemplate = serde_json::from_str(&text).unwrap();
let again = template.create_ui(&stage.elements, &stage.sheets);
assert!(again.root.find("ok").is_some());
```

## Screens, HUDs and windows

| Task | Rust | Java |
|---|---|---|
| Open a screen | `client.open_screen(ui, now)` | `ModularUIScreen` |
| Close it | `client.close_screen()` | `Screen.onClose` |
| HUD layer | `client.huds`: `add(name, \|\| Option<ModularUI>)`, the lowest first ([`hud.rs`](../crates/ldlib2/src/client/hud.rs)) | `ModularHudLayer` |
| Window of the system | `client.windows.open(ui, size, framebuffer)` gives an id; the host makes the window ([`window.rs`](../crates/ldlib2/src/client/window.rs)) | `ModularUIWindow` |
| Inspect a UI | `UiDebugger` in [`nodegraph/gui/debugger.rs`](../crates/ldlib2/src/nodegraph/gui/debugger.rs), `DebugScreen` in [`gui/holder/debug.rs`](../crates/ldlib2/src/gui/holder/debug.rs) | `ModularUI.enableDebugger`, F3 |
| Fonts | [`client/font`](../crates/ldlib2/src/client/font/mod.rs), set by `ClientConfig`. **The rasteriser is the host's** | `LDFontManager`, FreeType |

![The UI debugger over a screen](docs/images/ui-debugger.png)
<!-- ui-debugger.png: UiDebugger floating over a screen, one element picked, its margin and padding boxes drawn -->

## Menus: server and client

A menu is one UI built on both sides, with item slots. The maker is called once on each side and **must build the same
tree**, since values are numbered in tree order.

```rust
use std::rc::Rc;

use ldlib2::gui::factory::LDMenuTypes;
use ldlib2::gui::holder::{ContainerUIHolder, MenuPlayer};
use ldlib2::gui::ui::widget::{Plain, UI};
use ldlib2::gui::ui::elements::slots::InventorySlots;
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::registry::{LDLRegister, RegistryError};

/// `PlayerUIMenuType.register`.
fn register(menus: &mut LDMenuTypes, kit: &Toolkit) -> Result<(), RegistryError> {
    let kit = kit.clone();
    menus.players.register(
        LDLRegister::new("mymod:backpack"),
        Rc::new(move |_: &Rc<dyn MenuPlayer>| {
            let kit = kit.clone();
            let make = move |player: &Rc<dyn MenuPlayer>| {
                let root = kit.element(Plain);
                let slots = InventorySlots::new(&kit);
                slots.bind(&player.inventory());
                root.add_child(&kit.element(slots));
                UI::new(root, Vec::new())
            };
            Some(Rc::new(make) as Rc<dyn ContainerUIHolder>)
        }),
    )
}

let kit = ldlib2::uitest::Stage::new(()).tools;
let mut menus = LDMenuTypes::new();
register(&mut menus, &kit).unwrap();
assert!(menus.players.get("mymod:backpack").is_some());
```

| Step | Server | Client |
|---|---|---|
| 1 | `player_ui`, `block_ui` or `held_item_ui` gives a `MenuProvider` | |
| 2 | `menus.open(&player, provider, id)` gives the menu and an `OpenMenu` to send | |
| 3 | `menu.ui().sync_manager().connect(..)` | `menus.read(&player, &packet)`, `connect`, `Client::open_menu` |
| Each tick | `menu.tick_server()`: false means close it | `Client::tick` |
| Shift-click | `menu.quick_move(slot)` | |

`BlockUIMenuType` → `menus.blocks` with a `BlockUI`; `HeldItemUIMenuType` → `menus.items` with a `HeldItemUI`. Neither
checks how far away the player is, as in Java. Slots, dragging and carrying stacks stay the game's: the host table is in
the header of [`gui/holder.rs`](../crates/ldlib2/src/gui/holder.rs).

## Values between two sides

[`gui/sync`](../crates/ldlib2/src/gui/sync/mod.rs). Bindings, RPC events and messages need the element to be in a UI
whose `sync_manager()` is connected.

```rust
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use ldlib2::gui::sync::{bind, DataBindingBuilder, UISyncManagerHolder};
use ldlib2::gui::ui::elements::controls::Switch;
use ldlib2::gui::ui::elements::Bindable;
use ldlib2::gui::ui::widget::{ModularUI, UI};
use ldlib2::math::Size;
use ldlib2::networking::UiPacket;
use ldlib2::uitest::{HarnessGame, Stage};

let stage = Stage::new(HarnessGame::default());
let machine_is_on = Rc::new(Cell::new(true)); // on the server

// The same code on both sides.
let build = |is_remote: bool| {
    let switch = stage.tools.element(Switch::new(&stage.tools));
    let (get, set) = (Rc::clone(&machine_is_on), Rc::clone(&machine_is_on));
    let binding = DataBindingBuilder::new(move || get.get(), move |on| set.set(on)).name("on");
    assert!(bind::<Switch>(&switch, &binding.build(is_remote)));
    let ui = ModularUI::new(UI::new(switch, Vec::new()), Instant::now());
    ui.init(Size::of(100, 100));
    ui
};
let (server, client) = (build(false), build(true));
let down: Rc<RefCell<Vec<UiPacket>>> = Rc::default();
let sent = Rc::clone(&down);
server.sync_manager().connect(move |packet| sent.borrow_mut().push(packet));

machine_is_on.set(false);
server.tick_server();
for packet in down.take() {
    assert!(packet.execute(&client).is_empty(), "nothing in it was refused");
}
assert!(!client.root().widget::<Switch>().unwrap().value());
```

| Java | Rust |
|---|---|
| `DataBindingBuilder.intVal(..)`, `bool`, `string`, … | `DataBindingBuilder::new(get, set)`, any serde type |
| `intValS2C`, `intValC2S`, … | `DataBindingBuilder::s2c(get)`, `::c2s(initial, set)` |
| `build()` | `build(is_remote)`. It is told the side |
| `RPCEventBuilder.simple(..)` | `RpcEvent::new(\|(slot, name): (i32, String)\| ..)`. Several arguments are one tuple |
| `element.addRPCEvent(event)`, `sendEvent` | `add_rpc_event(&event)` returns an emitter: `send(args)`, `request(args, callback)` |
| `onMessage`, `sendMessage` | `on_message`, `send_message` |

> **A server runs whatever a client asks for.** An `RpcEvent` has no direction. Check the arguments in the executor.
> Java logs a bad packet. This crate has no log and returns `SyncError`s: look at them.

An answer that does not come within `RETURN_TICKS` (600) is dropped, and its callback with it.

## What is not here

| Java | Instead |
|---|---|
| Pixels: `drawTexture` to a framebuffer, render targets, shader compiling | `DrawList`, for the host |
| JEI, REI, EMI | `ItemSlot::lookup`, `Bindable::set_value`, `ModularUI::extra_areas` |
| KubeJS, Kotlin DSL, Compose | nothing |
| Regex validators and regex element lookups | a closure |
| `Eyedropper` | commented out in Java too |
| Text wrapping in `TextArea`, input methods | not in Java either |

What the UI tests leave out, and what that would have caught, is in the header of
[`tests/ui/main.rs`](../crates/ldlib2/tests/ui/main.rs): mainly pixels, shaders and the world.
