# Java to Rust

Where every package of `com.lowdragmc.lowdraglib2` went, and how the common things are written now.

- [The five changes behind all others](#the-five-changes-behind-all-others) · [Idioms](#idioms)
- [Annotations](#annotations) · [Side by side](#side-by-side)
- [Every package](#every-package): [root](#root-and-small-packages) · [client](#client) · [gui](#gui) · [syncdata](#syncdata) · [configurator](#configurator) · [editor](#editor) · [nodegraphtookit](#nodegraphtookit) · [uitest](#uitest) · [utils](#utils) · [math](#math)
- [Not ported](#not-ported)

The `//!` header of each Rust file has a finer table, class by class, with what was dropped and every deviation. This
page is the map to those.

## The five changes behind all others

| | Java | Rust | So |
|---|---|---|---|
| 1 | Minecraft is everywhere | It is behind [`ClientHost`](../crates/ldlib2/src/client/mod.rs) and [`ServerHost`](../crates/ldlib2/src/core.rs) | The library is tested without a game, and somebody has to be the host: [horizon-mod.md](horizon-mod.md) |
| 2 | Reflection reads annotations | Fields, methods and registrations are **declared** | A field is a key with two closures. See [Annotations](#annotations) |
| 3 | A `static INSTANCE` for each registry | A field of `Client`, `Server` or whatever uses it | You pass it, and two of them can exist, as in a test |
| 4 | Widgets extend `UIElement` | An element **has** a [`Widget`](../crates/ldlib2/src/gui/ui/widget.rs) | `kit.element(Button::new(kit))`, and `element.widget::<Button>()` to get it back |
| 5 | Drawing calls OpenGL | Drawing returns data: a [`DrawList`](../crates/ldlib2/src/gui/ui/rendering/batch.rs) | The host has the device |

## Idioms

| Java | Rust |
|---|---|
| `CompoundTag`, `ListTag`, `Tag` | `CompoundTag` is a `serde_json::Map`, and a `Tag` is a `serde_json::Value`. **There is no binary NBT** |
| `Codec<T>`, `StreamCodec<…>`, `INBTSerializable` | `Serialize` and `Deserialize`, for files and for the wire |
| `ResourceLocation` | A `String`: `"mymod:lamp"` |
| `ItemStack`, `BlockState`, `BlockPos`, `Direction` | Plain values in [`utils/data.rs`](../crates/ldlib2/src/utils/data.rs), which name things by id. An empty stack is `None` |
| `FluidStack`, `IItemHandlerModifiable`, `IFluidHandler` | [`misc.rs`](../crates/ldlib2/src/misc.rs): `ItemHandler`, `FluidHandler` |
| `Component` | [`Text`](../crates/ldlib2/src/gui/ui/elements/text.rs). `Component.literal(s)` is `Text::literal(s)`, and `Component.translatable(k)` is a `&str` given to `set_text` |
| joml `Vector2f`, `Matrix4f`, `Quaternionf` | [`glam`](https://docs.rs/glam) `Vec2`, `Mat4`, `Quat` |
| `Yoga…`, `Taffy…` | [`taffy`](https://docs.rs/taffy) itself, and [`Length`](../crates/ldlib2/src/gui/ui/style/values.rs) |
| `LDLib2.RANDOM` | A [`Rng`](../crates/ldlib2/src/utils/rng.rs) you pass |
| `Minecraft.getInstance()` | A question of the host's. There is no global |
| `Player` in a menu | [`MenuPlayer`](../crates/ldlib2/src/gui/holder.rs) |
| A listener object | A closure. It returns a `Subscription`, and **dropping that does not unsubscribe** |
| `null` | `Option` |
| An exception, or a line in the log | A returned error, or `false`. The library logs nothing |
| `synchronized`, `volatile`, a worker thread for sync | One thread and `Rc`. Only [`async`](../crates/ldlib2/src/async.rs) and searches have threads |

## Annotations

### Fields that are synced or saved

They are methods of [`ManagedKey`](../crates/ldlib2/src/syncdata/field.rs). [syncdata.md](syncdata.md#annotations) has
them in detail.

| Java | Rust |
|---|---|
| `@DescSynced` | `.dest_sync()` |
| `@Persisted`, `key = "…"` | `.persisted()`, `.persistent_key("…")` |
| `@Persisted(subPersisted = true)` | a `SubField` of [`PersistedParser`](../crates/ldlib2/src/utils/persisted_parser.rs) |
| `@LazyManaged` | `.lazy()` |
| `@DropSaved` | `.drop_saved()` |
| `@RequireRerender` | `.require_rerender()` |
| `@ConditionalSynced(methodName = …)` | `.conditional_synced(closure)` |
| `@UpdateListener(methodName = …)` | `.on_update(closure)` |
| `@ReadOnlyManaged(…)` | `.read_only_managed(ReadOnlyManaged)` |
| `@SkipPersistedValue(field = …)` | `PersistedParser::skip` |
| `@ManagedCodec` | the two closures of the key: they may read and write another type than the field has |
| `@RPCMethod` | an [`RpcMethod`](../crates/ldlib2/src/syncdata/rpc.rs), added with `FieldHolder::push_rpc` |

### Fields that are edited

They are fields of [`Configurable`](../crates/ldlib2/src/configurator/core.rs). See [configurable.md](configurable.md).

| Java | Rust |
|---|---|
| `@Configurable(name, tips, collapse …)` | `Configurable { name, tips, collapse, .. }`. `key` and `persisted` are the `ManagedKey`'s |
| `@ConfigNumber(range, wheel)` | `Configurable::number`: `ConfigNumber` |
| `@ConfigSelector`, `@ConfigList`, `@ConfigSearch` | `selector`, `list`, `search`, with closures where Java names a method |
| `@ConfigHeader`, `@ConfigRL` | `header`, `registry` |
| `@ConfigColor`, `@ConfigHDR` | `color` |
| `@DefaultValue` | `default` |
| `@ConfigSetter` | the setter closure of the `ManagedKey` |

### Everything else

| Java | Rust |
|---|---|
| `@LDLRegister`, `@LDLRegisterClient` | An [`LDLRegister`](../crates/ldlib2/src/registry.rs) value, given to the registry with the thing it is about |
| `@RPCPacket("id")` | `RpcPackets::register("id", …)` |
| `@NodeAttribute(name, group, graphTypes)` | `NodeType::new(name, node)`, `Node::group`, and the list a `Graph` returns from `support_nodes` |
| `@LDLibPlugin` | The line after `Client::new` |

## Side by side

### A synced and saved field

```java
@Persisted @DescSynced @UpdateListener(methodName = "onEnergyChanged")
private int energy;
```

```rust
use std::cell::RefCell;
use std::rc::Rc;

use ldlib2::syncdata::{
    Accessor, BlockEntityHolder, FieldHolder, ManagedKey, PersistManagedHolder, SyncHolder,
};
use ldlib2::utils::data::{BlockPos, CompoundTag};

#[derive(Default)]
struct Machine {
    energy: i32,
}

type Shared = Rc<RefCell<Machine>>;

/// Once for the type: what the annotations on its fields said.
fn machine_fields() -> FieldHolder<Machine> {
    let energy = ManagedKey::new(
        "energy",
        |machine: &Shared| machine.borrow().energy,
        Some(|machine: &Shared, value| machine.borrow_mut().energy = value),
        Accessor::unique(),
    );
    let energy = energy
        .dest_sync() // @DescSynced
        .persisted() // @Persisted
        .on_update(|_, old, new| println!("{old} -> {new}")); // @UpdateListener
    let mut fields = FieldHolder::new("Machine");
    fields.push(Rc::new(energy));
    fields
}

#[test]
fn energy_is_synced_and_saved() {
    let fields = machine_fields();
    let make = || BlockEntityHolder::new(Shared::default(), &fields, BlockPos::ZERO, || {}, || {});
    let (server, client) = (make(), make());

    server.state().borrow_mut().energy = 5;
    let update = server.sync(false).expect("it changed");
    assert!(client.handle_sync_packet(&update));
    assert_eq!(client.state().borrow().energy, 5);

    let mut saved = CompoundTag::new();
    server.save_managed_persistent_data(&mut saved, false);
    let loaded = make();
    assert!(loaded.load_managed_persistent_data(&saved));
    assert_eq!(loaded.state().borrow().energy, 5);
}
```

A field is not told when it changes. `sync` compares it with what was sent last, as in Java.

### A value on both sides

```java
new Switch().bind(DataBindingBuilder.bool(() -> isOn, value -> isOn = value).build());
PlayerUIMenuType.register(LAMP_UI, ignored -> player -> createUI(player));
```

```rust
use std::cell::Cell;
use std::rc::Rc;

use ldlib2::gui::factory::LDMenuTypes;
use ldlib2::gui::holder::{ContainerUIHolder, MenuPlayer};
use ldlib2::gui::sync::{DataBindingBuilder, bind};
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::elements::controls::Switch;
use ldlib2::gui::ui::widget::{Plain, UI};
use ldlib2::registry::{LDLRegister, RegistryError};

const LAMP_UI: &str = "mymod:lamp";

/// Once on each side, with the same in it. `is_on` is the server's; a client's copy is never read.
fn register(
    types: &mut LDMenuTypes,
    kit: Toolkit,
    is_on: Rc<Cell<bool>>,
) -> Result<(), RegistryError> {
    let ui = move |player: &Rc<dyn MenuPlayer>| {
        let switch = kit.element(Switch::new(&kit));
        let (get, set) = (Rc::clone(&is_on), Rc::clone(&is_on));
        let binding = DataBindingBuilder::new(move || get.get(), move |value| set.set(value));
        bind::<Switch>(&switch, &binding.build(player.is_remote()));
        let root = kit.element(Plain);
        root.add_child(&switch);
        UI::new(root, Vec::new())
    };
    let ui: Rc<dyn ContainerUIHolder> = Rc::new(ui);
    let register = LDLRegister::new(LAMP_UI);
    types
        .players
        .register(register, Rc::new(move |_| Some(Rc::clone(&ui))))
}
```

| Java | Rust |
|---|---|
| `DataBindingBuilder.bool`, `string`, `intVal`, `itemStack` … | `DataBindingBuilder::new(get, set)`, for any type serde can write |
| `boolS2C` … | `DataBindingBuilder::s2c(get)` |
| `.build()`, which asks what side it is on | `.build(is_remote)`, which is told |
| `new BindableValue<int[]>()` | `BindableValue`, whose value is a `serde_json::Value` |
| `addServerEventListener(MOUSE_DOWN, …)`, `setOnServerClick` | `element.on_server(EventKind::MouseDown, …)`, and `Click` |
| `RPCEventBuilder.simple(int.class, …, f)`, `addRPCEvent`, `emitter.send` | [`RpcEvent::new(f)`](../crates/ldlib2/src/gui/sync/rpc.rs), `add_rpc_event`, `RpcEmitter::send`. Several parameters are one tuple |
| `emitter.<Integer>send(result -> …, 1, 2)` | `emitter.request((1, 2), \|result\| …)` |
| `sendMessage`, `onMessage` | `send_message`, `on_message` |

A menu needs a clock. On wasm read [what a wasm mod cannot do](horizon-mod.md#what-a-wasm-mod-cannot-do) first.

### A value on a client alone

| Java | Rust |
|---|---|
| `label.bindDataSource(SupplierDataSource.of(() -> …))` | `bind_source::<TextElement>(&element, \|\| …)`: see [getting-started.md](getting-started.md#a-first-ui) |
| `field.bindObserver(value -> …)`, `setTextResponder` | `Bindable::on_change(\|value\| …)` |
| `TrackData` (Kotlin) | a `Rc<Cell<T>>` and the two above |

### A packet anybody can send

```java
@RPCPacket("greet")
public static void greet(RPCSender sender, String message) { … }
RPCPacketDistributor.rpcToServer("greet", "hello");
```

`server.packets.register("mymod:greet", 1, |sender, arguments| …)`, and `packets.call("mymod:greet", &[json!("hello")])`
for the bytes, which you send. There is a complete one in [horizon-mod.md](horizon-mod.md#on-a-server). Both sides
register the same names. A client that has joined somebody else's server has no `Server`, so it needs an
[`RpcPackets`](../crates/ldlib2/src/networking.rs) of its own.

### Something to configure

```java
@Configurable(name = "Price", tips = "Cost paid by the player")
@ConfigNumber(range = {0, 9999})
public int price = 10;
```

```rust
use std::cell::RefCell;
use std::rc::Rc;

use ldlib2::configurator::core::{ConfigNumber, Configurable, IConfigurable};
use ldlib2::configurator::parser::{ConfiguratorAccessors, ConfiguratorParser, UnknownField};
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::elements::inspector::Inspector;
use ldlib2::gui::ui::widget::UIElement;
use ldlib2::syncdata::{Accessor, FieldHolder, ManagedKey, TypeDesc};

struct ShopEntry {
    price: i32,
}

type Shared = Rc<RefCell<ShopEntry>>;

fn shop_entry(entry: &Shared) -> Result<Rc<dyn IConfigurable>, UnknownField> {
    let price = ManagedKey::new(
        "price",
        |entry: &Shared| entry.borrow().price,
        Some(|entry: &Shared, value| entry.borrow_mut().price = value),
        Accessor::unique(),
    );
    let mut fields = FieldHolder::new("ShopEntry");
    fields.push(Rc::new(price.persisted()));

    // @Configurable(name = "Price", tips = …) @ConfigNumber(range = {0, 9999})
    let annotations = Configurable {
        name: "Price".to_owned(),
        tips: vec!["Cost paid by the player".to_owned()],
        number: Some(ConfigNumber::range(0.0, 9999.0)),
        ..Configurable::default()
    };
    let accessors = Rc::new(ConfiguratorAccessors::with_builtins());
    let parser = ConfiguratorParser::new(Rc::new(fields), accessors).field(
        "price",
        TypeDesc::Named("Int"),
        annotations,
    )?;
    Ok(Rc::new(Rc::new(parser).bind(entry)))
}

/// `new Inspector().inspect(entry)`.
fn inspector(kit: &Toolkit, entry: &Shared) -> Result<UIElement, UnknownField> {
    let inspector = Inspector::new(kit);
    inspector.inspect(shop_entry(entry)?);
    Ok(kit.element(inspector))
}
```

`"Int"` is a [`TypeDesc`](../crates/ldlib2/src/syncdata/accessor.rs): with it the parser finds the editor, for there is
no `Class<?>` to look it up by. A field name that was not declared is an `UnknownField` error.

### A graph

```java
@NodeAttribute(name = "concat", group = "text", graphTypes = {TextGraph.class})
public class Concat extends Node { … }
```

```rust
use std::rc::Rc;

use glam::Vec2;
use ldlib2::nodegraph::{
    Graph, GraphModel, Node, NodeType, PortDefinitionContext, PortKey, TypeHandle, TypeHandles,
};

/// `@NodeAttribute(name = "concat", group = "text")`.
struct Concat;

impl Node for Concat {
    fn display_name(&self) -> String {
        "Concat".to_owned()
    }

    fn group(&self) -> &str {
        "text"
    }

    fn define_ports(&self, context: &mut PortDefinitionContext<'_>) {
        context.add_input_port("a", TypeHandle::STRING);
        context.add_input_port("b", TypeHandle::STRING);
        context.add_output_port("out", TypeHandle::STRING);
    }
}

/// `extends Graph`, and its `GraphNodeRegistry`.
struct TextGraph {
    nodes: Vec<NodeType>,
    types: TypeHandles,
}

impl Graph for TextGraph {
    fn name(&self) -> &str {
        "mymod:text"
    }

    fn support_nodes(&self) -> &[NodeType] {
        &self.nodes
    }

    fn types(&self) -> &TypeHandles {
        &self.types
    }
}

#[test]
fn two_nodes_are_wired() {
    let kind = TextGraph {
        nodes: vec![NodeType::new("concat", Concat)],
        types: TypeHandles::with_builtins(),
    };
    let mut graph = GraphModel::new(Rc::new(kind));
    let first = graph.create_node("concat", Vec2::ZERO).unwrap();
    let second = graph.create_node("concat", Vec2::new(200.0, 0.0)).unwrap();
    let wire = graph.create_wire(&PortKey::input(second, "a"), &PortKey::output(first, "out"));
    assert!(wire.is_some());
}
```

Elements name each other by uid and not by reference, so everything is asked of the `GraphModel`.

### An element of your own

```java
@LDLRegister(name = "lamp", registry = "ldlib2:ui_element")
public class Lamp extends UIElement {
    @Override public void drawBackgroundAdditional(GUIContext context) { … }
}
```

```rust
use ldlib2::client::Client;
use ldlib2::gui::ui::style::values::Texture;
use ldlib2::gui::ui::widget::Widget;

/// `<lamp/>`, which a stylesheet selects as `lamp`.
struct Lamp;

impl Widget for Lamp {
    fn element_name(&self) -> &str {
        "lamp"
    }
}

/// After [`Client::new`]. False when the name is taken.
fn add_lamp(client: &mut Client) -> bool {
    let yellow = Texture::fill(0xffff_ff00_u32 as i32);
    client.painter.add(move |_: &Lamp, to| to.fill(&yellow));
    client.elements.borrow_mut().register(|| Lamp)
}
```

What an element is and how it is drawn are apart. The second is registered with the client's
[`Painter`](../crates/ldlib2/src/client/paint.rs), by the type of the widget.

### Commands

| Java | Rust |
|---|---|
| Brigadier's `Commands.literal("a").then(…)` | `Command::new("a", vec![…])` |
| `.executes(context -> …)` | `Command::leaf("b", \|source\| Ok("said".into()))` |
| an argument | `Command::with_text("c", suggest, \|source, text\| …)`: one text, to the end of the line |
| `CommandSourceStack` | `CommandSource` on a server, and the `Client` itself on a client |

## Every package

Paths are in [`crates/ldlib2/src`](../crates/ldlib2/src/lib.rs). The fourteen modules of `lib.rs` are `async` (written
`r#async`), `client`, `configurator`, `core`, `editor`, `gui`, `math`, `misc`, `networking`, `nodegraph`, `registry`,
`syncdata`, `uitest` and `utils`.

### Root and small packages

| Java | Rust | What changed |
|---|---|---|
| `LDLib2`, `Platform`, `CommonProxy`, `CommonListeners`, `ServerCommands` | [`core.rs`](../crates/ldlib2/src/core.rs) | `Server`, `ServerHost`, `Platform`. One value instead of statics and events |
| `LDLib2Registries` | nowhere: each map is a field of what uses it | `UI_ELEMENTS` → `Client::elements`, `RENDERERS` → `RendererRegistry`, `SCREEN_TESTS` → `Client::add_screen_test`, `MENU_TESTS` → `Server::add_menu_test`. All of them are in the header of `core.rs` |
| `async` | [`async.rs`](../crates/ldlib2/src/async.rs) | A period begins with a tick and not by a clock. Syncing itself cannot be done in one |
| `registry`, `registry.annotation` | [`registry.rs`](../crates/ldlib2/src/registry.rs) | `LDLRegistry<V>` with explicit registration. No scan of classes |
| `misc` | [`misc.rs`](../crates/ldlib2/src/misc.rs) | Six cycling and tag handlers are one `Cycle`. `PlayerInventoryTransfer` is the game's |
| `networking`, `.rpc`, `.both`, `.s2c` | [`networking.rs`](../crates/ldlib2/src/networking.rs) | `RpcPackets` and `UiPacket`, which are bytes. Sending is the host's |
| `plugin` | — | The line after `Client::new` |
| `integration` | — | [Not ported](#not-ported) |
| `core.mixins`, 61 files | — | [Not ported](#not-ported) |

### client

| Java | Rust | What changed |
|---|---|---|
| `client`: `ClientProxy`, `ClientEventListener` | [`client/mod.rs`](../crates/ldlib2/src/client/mod.rs) | `Client`: a method for each event |
| `ClientCommands` | [`client/commands.rs`](../crates/ldlib2/src/client/commands.rs) | No Brigadier |
| `LDLibClientConfig` | [`client/config.rs`](../crates/ldlib2/src/client/config.rs) | A page of `EditorSettings`. `uiBatching` is gone: there is no other way to draw |
| `GameFrameCapture`, `RenderTargetScope` | [`client/capture.rs`](../crates/ldlib2/src/client/capture.rs) | A request, and a name for the image |
| `client.font`, `.glyph` | [`client/font/`](../crates/ldlib2/src/client/font/mod.rs) | Distance field, atlas and layout are here. Rasterising an outline is `FontHost::face` |
| `client.renderer`, `.block`, `.impl`, `client.model` | [`client/renderer.rs`](../crates/ldlib2/src/client/renderer.rs) | A `Renderer` names models and does not draw them. `BlockRenderers` says which block has which |
| `client.scene`, `client.utils`, `.glu` | [`client/scene.rs`](../crates/ldlib2/src/client/scene.rs) | A `ScenePass`: a camera and lists of what to draw |
| `client.shader` | [`client/shader.rs`](../crates/ldlib2/src/client/shader.rs) | Definitions, source and uniform values. Compiling is the host's |
| `client.shader.management`, `.uniform` | — | GL calls with names, unused in Java but by the reload command |
| `client.window` | [`client/window.rs`](../crates/ldlib2/src/client/window.rs) | What a window's UI does. Making one is the host's |

### gui

| Java | Rust | What changed |
|---|---|---|
| `gui`: `ColorPattern`, `LDLibFonts` | [`gui/ui/elements/skin.rs`](../crates/ldlib2/src/gui/ui/elements/skin.rs), [`client/font`](../crates/ldlib2/src/client/font/mod.rs) | Only the patterns that elements use |
| `gui.ui`: `UIElement`, `UI`, `ModularUI`, `Style`, `UISubtreeCulling` | [`gui/ui/widget.rs`](../crates/ldlib2/src/gui/ui/widget.rs) | Handles. A child is held strongly and a parent weakly |
| `gui.ui.UITemplate` | [`gui/ui/template.rs`](../crates/ldlib2/src/gui/ui/template.rs) | |
| `gui.ui.event` | [`gui/ui/widget.rs`](../crates/ldlib2/src/gui/ui/widget.rs) | `EventKind` and `UIEvent`. `addEventListener(kind, f, true)` is `on_capture` |
| `gui.ui.layout` | [`gui/ui/layout.rs`](../crates/ldlib2/src/gui/ui/layout.rs) | One setter for a number, a percentage and a keyword |
| `gui.ui.style`, `.animation`, `.properties`, `.values` | [`gui/ui/style/`](../crates/ldlib2/src/gui/ui/style/mod.rs) | 23 value classes are one enum, and 18 property classes a table. Sizes of `min-content` and its likes, and the layout direction, are not in taffy 0.9 and count as `auto` |
| `gui.ui.styletemplate`: `Sprites`, `MCSprites`, `OreSprites`, `FlexIcons` | [`gui/ui/elements/skin.rs`](../crates/ldlib2/src/gui/ui/elements/skin.rs) | Only what the elements use, and private. Name a sprite in LSS: `sprite(…)` |
| `gui.ui.elements` | [`gui/ui/elements/`](../crates/ldlib2/src/gui/ui/elements/mod.rs) | Siblings are one struct: `Slider` and `Scroller` are `RangeBar`, `Label` and `TextElement` are `TextElement`, `VirtualScrollerView` is `ScrollerView::virtual_rows` |
| `gui.ui.elements.codeeditor`, `.language` | [`code.rs`](../crates/ldlib2/src/gui/ui/elements/code.rs), [`text_area.rs`](../crates/ldlib2/src/gui/ui/elements/text_area.rs) | |
| `gui.ui.elements.inventory` | [`slots.rs`](../crates/ldlib2/src/gui/ui/elements/slots.rs) | Call `bind` with the inventory. Java finds the player itself |
| `gui.ui.data` | [`keywords.rs`](../crates/ldlib2/src/gui/ui/elements/keywords.rs), [`style/values.rs`](../crates/ldlib2/src/gui/ui/style/values.rs) | |
| `gui.ui.rendering`, `.batch` | [`gui/ui/rendering.rs`](../crates/ldlib2/src/gui/ui/rendering.rs), [`batch.rs`](../crates/ldlib2/src/gui/ui/rendering/batch.rs) | `GuiContext` ends in a `DrawList` |
| `gui.ui.debugger` | [`nodegraph/gui/debugger.rs`](../crates/ldlib2/src/nodegraph/gui/debugger.rs) | It is next to the graph's panels because it was ported with them |
| `gui.ui.utils`: `HistoryStack` | [`utils/history.rs`](../crates/ldlib2/src/utils/history.rs) | Java has two |
| `gui.ui.utils`: `CursorOverlay`, `PrivateClipboard`, `RawInputGate` | [`uitest`](../crates/ldlib2/src/uitest/mod.rs) | |
| `gui.ui.window` | [`client/window.rs`](../crates/ldlib2/src/client/window.rs) | |
| `gui.texture` | [`gui/texture.rs`](../crates/ldlib2/src/gui/texture.rs) | A `Texture` is a value with the shape, colour and transform. `Texture::parse` reads LSS |
| `gui.util` | [`gui/ui/util.rs`](../crates/ldlib2/src/gui/ui/util.rs) | |
| `gui.sync`, `.bindings`, `.bindings.impl`, `.rpc` | [`gui/sync/`](../crates/ldlib2/src/gui/sync/mod.rs) | `IDataConsumer`, `IObservable` and `IBindable` are one trait, `Bindable` |
| `gui.factory` | [`gui/factory.rs`](../crates/ldlib2/src/gui/factory.rs) | A block is an id that a UI is registered under, and no class that implements `BlockUI` |
| `gui.holder`, `gui.event` | [`gui/holder.rs`](../crates/ldlib2/src/gui/holder.rs) | `ContainerMenuEvent.Create` is `LDMenuTypes::on_create` |
| `gui.slot` | [`gui/slot.rs`](../crates/ldlib2/src/gui/slot.rs) | |
| `gui.hud` | [`client/hud.rs`](../crates/ldlib2/src/client/hud.rs) | A layer ticks with the game and not while it is drawn |
| `gui.editor`, `.view` | [`gui/editor/`](../crates/ldlib2/src/gui/editor/mod.rs) | |

### syncdata

| Java | Rust | What changed |
|---|---|---|
| `syncdata.annotation`, `.field` | [`syncdata/field.rs`](../crates/ldlib2/src/syncdata/field.rs) | [Annotations](#annotations) are methods |
| `syncdata.accessor` and its four packages, `AccessorRegistries` | [`syncdata/accessor.rs`](../crates/ldlib2/src/syncdata/accessor.rs) | Most of it is serde's |
| `syncdata.mark` | [`syncdata/mark.rs`](../crates/ldlib2/src/syncdata/mark.rs) | |
| `syncdata.var` | [`syncdata/var.rs`](../crates/ldlib2/src/syncdata/var.rs) | |
| `syncdata.ref` | [`syncdata/ref_impl.rs`](../crates/ldlib2/src/syncdata/ref_impl.rs) | `ref` is a keyword: the module is `r#ref` |
| `syncdata.storage` | [`syncdata/storage.rs`](../crates/ldlib2/src/syncdata/storage.rs) | It is kept next to the object and not in it |
| `syncdata.holder` | [`syncdata/holder.rs`](../crates/ldlib2/src/syncdata/holder.rs) | |
| `syncdata.holder.blockentity` | [`syncdata/block_entity.rs`](../crates/ldlib2/src/syncdata/block_entity.rs) | Five interfaces are one `BlockEntityHolder` |
| `syncdata.rpc` | [`syncdata/rpc.rs`](../crates/ldlib2/src/syncdata/rpc.rs) | |
| `IManaged` | — | The storage and the field holder are values |
| `IPersistedSerializable` | [`syncdata/persisted.rs`](../crates/ldlib2/src/syncdata/persisted.rs) | |
| `IContentVersion`, `IContentChangeAware`, `ISubscription`, `SyncValueHolder` | [`content_version.rs`](../crates/ldlib2/src/syncdata/content_version.rs), [`subscription.rs`](../crates/ldlib2/src/syncdata/subscription.rs), [`holder.rs`](../crates/ldlib2/src/syncdata/holder.rs) | |
| `syncdata.utils` | — | `TypeFabricator` and `StackSnapshots` have nothing to do |

### configurator

| Java | Rust | What changed |
|---|---|---|
| `configurator`, `.annotation` | [`configurator/core.rs`](../crates/ldlib2/src/configurator/core.rs) | A `Configurator` is a description of a row, and no widget |
| `ConfiguratorParser`, `ConfiguratorAccessors` | [`configurator/parser.rs`](../crates/ldlib2/src/configurator/parser.rs) | It walks declared fields |
| `configurator.accessors` | [`configurator/accessors.rs`](../crates/ldlib2/src/configurator/accessors.rs) | Forty classes are a table by `TypeDesc` |
| `configurator.ui` | [`configurator/ui.rs`](../crates/ldlib2/src/configurator/ui.rs) and [`ui/`](../crates/ldlib2/src/configurator/ui/row.rs) | One widget, given what it edits |

### editor

| Java | Rust | What changed |
|---|---|---|
| `editor.ClipboardManager` | `Game::clipboard` | |
| `editor.project` | [`editor/project.rs`](../crates/ldlib2/src/editor/project.rs) | `Project` and `ProjectType`. A file is JSON: `.shop.json` and not `.shop.nbt` |
| `editor.keymap`, `.ui` | [`editor/keymap/`](../crates/ldlib2/src/editor/keymap/mod.rs) | |
| `editor.settings` | [`editor/settings/`](../crates/ldlib2/src/editor/settings/mod.rs) | |
| `editor.resource`, `editor.ui.resource` | [`editor/resource.rs`](../crates/ldlib2/src/editor/resource.rs) and [`resource/`](../crates/ldlib2/src/editor/resource/kind.rs) | A kind of resource is a value, `ResourceKind`, and no subclass of `Resource` |
| `editor.ui` | [`editor/ui/shell.rs`](../crates/ldlib2/src/editor/ui/shell.rs), [`dock.rs`](../crates/ldlib2/src/editor/ui/dock.rs), [`area.rs`](../crates/ldlib2/src/editor/ui/area.rs), [`window.rs`](../crates/ldlib2/src/editor/ui/window.rs), [`store.rs`](../crates/ldlib2/src/editor/ui/store.rs) | You do not extend `Editor`. You give it `EditorOptions` and add views |
| `editor.ui.browser` | [`editor/browser.rs`](../crates/ldlib2/src/editor/browser.rs) | |
| `editor.ui.floating`, `.menu`, `.view` | [`floating.rs`](../crates/ldlib2/src/editor/ui/floating.rs), [`menu.rs`](../crates/ldlib2/src/editor/ui/menu.rs), [`history_view.rs`](../crates/ldlib2/src/editor/ui/history_view.rs), [`resource_view.rs`](../crates/ldlib2/src/editor/ui/resource_view.rs) | `InspectorView` is an `Inspector` |
| `editor.ui.sceneeditor` and below | [`editor/ui/scene/`](../crates/ldlib2/src/editor/ui/scene/mod.rs) | |

### nodegraphtookit

The spelling is Java's. Here it is `nodegraph`.

| Java | Rust | What changed |
|---|---|---|
| `api.graph`, `model.graph` | [`nodegraph/graph/`](../crates/ldlib2/src/nodegraph/graph/mod.rs) | `Graph` is a trait with three required methods, and `GraphModel` owns everything |
| `api.node`, `model.node.definition` | [`nodegraph/definition.rs`](../crates/ldlib2/src/nodegraph/definition.rs) | `Node` is a trait. Contexts and blocks are a `NodeRole` |
| `model.node` | [`nodegraph/node.rs`](../crates/ldlib2/src/nodegraph/node.rs) | A tower of classes is one enum, `NodeKind` |
| `api.port` | [`nodegraph/port.rs`](../crates/ldlib2/src/nodegraph/port.rs) | A port is its node, direction and name: `PortKey` |
| `api.type`, `model.constant` | [`nodegraph/types.rs`](../crates/ldlib2/src/nodegraph/types.rs) | A `TypeHandle` is a name. Register the type in `TypeHandles` |
| `api.variable`, `model.variable`, `model.group` | [`nodegraph/variable.rs`](../crates/ldlib2/src/nodegraph/variable.rs) | |
| `model.wire`, `model.wiget`, `model` | [`wire.rs`](../crates/ldlib2/src/nodegraph/wire.rs), [`widget.rs`](../crates/ldlib2/src/nodegraph/widget.rs), [`element.rs`](../crates/ldlib2/src/nodegraph/element.rs) | |
| `gui` and its ten packages | [`nodegraph/gui/`](../crates/ldlib2/src/nodegraph/gui/mod.rs) | One canvas that draws a list, instead of an element for each node and port |
| `gui.dependency` | — | Nothing keeps a copy of what it shows |
| `editor` | [`nodegraph/editor/`](../crates/ldlib2/src/nodegraph/editor/mod.rs) | A graph is opened with where it is from, a `GraphOrigin` |

### uitest

| Java | Rust | What changed |
|---|---|---|
| `uitest`: `UIScenario`, `ScenarioBuilder`, `UITestRunner` | [`uitest/runner.rs`](../crates/ldlib2/src/uitest/runner.rs), [`context.rs`](../crates/ldlib2/src/uitest/context.rs), [`gestures.rs`](../crates/ldlib2/src/uitest/gestures.rs), [`checks.rs`](../crates/ldlib2/src/uitest/checks.rs) | A scenario is a function whose steps return. It runs in `cargo test` |
| `uitest.input`, `.target`, `.report`, `.capture` | files of the same names in [`uitest/`](../crates/ldlib2/src/uitest/mod.rs) | A capture is a list of draws and no picture |
| `uitest.mp` | [`uitest/wire.rs`](../crates/ldlib2/src/uitest/wire.rs) | Sides in one process |
| `uitest.par`, `.proc` | [`uitest/shard.rs`](../crates/ldlib2/src/uitest/shard.rs) | The plan only. `cargo test` has the threads |
| `uitest.record` | [`uitest/record/`](../crates/ldlib2/src/uitest/record/mod.rs) | Everything of a video but its pixels |
| `UITestBootstrap`, `WorldBootstrap`, `WorldRules` | — | There is no game to get ready |

### utils

| Java | Rust |
|---|---|
| `AssetFiles`, `AssetMounts`, `PackAssets`, `ResourceHelper`, `CustomResourcePack` | [`utils/assets.rs`](../crates/ldlib2/src/utils/assets.rs) |
| `Builder3D`, `ShapeUtils`, `Vector3fHelper` | [`utils/shape.rs`](../crates/ldlib2/src/utils/shape.rs) |
| `ByteBufUtil`, `LDLibExtraCodecs` | [`utils/codecs.rs`](../crates/ldlib2/src/utils/codecs.rs), [`utils/number.rs`](../crates/ldlib2/src/utils/number.rs) |
| `ColorUtils` | [`utils/color.rs`](../crates/ldlib2/src/utils/color.rs) |
| `FileUtility` | [`utils/files.rs`](../crates/ldlib2/src/utils/files.rs) |
| `FluidHelper`, `RayTraceHelper` | [`utils/ray.rs`](../crates/ldlib2/src/utils/ray.rs) |
| `HistoryStack` | [`utils/history.rs`](../crates/ldlib2/src/utils/history.rs) |
| `IdentityMap`, `Scope` | [`utils/identity.rs`](../crates/ldlib2/src/utils/identity.rs), [`utils/scope.rs`](../crates/ldlib2/src/utils/scope.rs) |
| `LocalizationUtils`, `TextUtilities` | [`utils/text.rs`](../crates/ldlib2/src/utils/text.rs) |
| `PersistedParser` | [`utils/persisted_parser.rs`](../crates/ldlib2/src/utils/persisted_parser.rs) |
| `ReflectionUtils`, `TypeUtils` | [`utils/types.rs`](../crates/ldlib2/src/utils/types.rs), the little that is left |
| `TagBuilder`, `TagUtils` | [`utils/tag.rs`](../crates/ldlib2/src/utils/tag.rs) |
| `XmlUtils` | [`utils/xml.rs`](../crates/ldlib2/src/utils/xml.rs) |
| `utils.animation` | [`utils/animation.rs`](../crates/ldlib2/src/utils/animation.rs) |
| `utils.consumer`: `Consumer4` to `Consumer16` | — a closure takes as many arguments as it likes. [`consumer.rs`](../crates/ldlib2/src/utils/consumer.rs) says so |
| `utils.data` | [`utils/data.rs`](../crates/ldlib2/src/utils/data.rs) |
| `utils.search` | [`utils/search.rs`](../crates/ldlib2/src/utils/search.rs) |
| `utils.virtuallevel` | [`utils/virtual_level.rs`](../crates/ldlib2/src/utils/virtual_level.rs) |

### math

| Java | Rust |
|---|---|
| `Position`, `Size`, `Rect`, `PositionedRect`, `Range`, `Ray` | files of the same names in [`math/`](../crates/ldlib2/src/math/mod.rs) |
| `GradientColor`, `HDRColor` | [`gradient_color.rs`](../crates/ldlib2/src/math/gradient_color.rs), [`hdr_color.rs`](../crates/ldlib2/src/math/hdr_color.rs) |
| `ITransform`, `Transform` | [`transform.rs`](../crates/ldlib2/src/math/transform.rs) |
| `Interpolations`, `math.interpolate` | [`interpolate.rs`](../crates/ldlib2/src/math/interpolate.rs) |
| `math.curve` | [`curve.rs`](../crates/ldlib2/src/math/curve.rs) |
| `math.noise` | [`noise.rs`](../crates/ldlib2/src/math/noise.rs) |

> `Rect`'s methods that shift edges repeat a bug of the Java, on purpose: see the header of
> [`rect.rs`](../crates/ldlib2/src/math/rect.rs).

## Not ported

| Java | Why |
|---|---|
| The 37 `*.dsl.kt` files | Kotlin. Setters chain here |
| `module.compose` | Kotlin's Compose compiler and runtime |
| `integration.xei`: JEI, REI, EMI | Mods for the JVM. What a viewer would ask is on `ItemSlot` |
| `integration.kjs` | KubeJS lets a script use classes by reflection |
| `integration.moddevmcp` | Commented out in Java |
| `core.mixins` | They change classes of Minecraft for want of an event. The table of what replaced each is in the header of [`core.rs`](../crates/ldlib2/src/core.rs) |
| `plugin` | Finds classes that want to be called. You call yours |
| `client.shader`: `HDRTarget`, `MsaaTarget`, `LDPostChain`, `management`, `uniform` | Render targets and GL calls |
| `gui.util.Eyedropper` | Commented out in Java |
| `test` | Where a test asserts something it is in [`crates/ldlib2/tests`](../crates/ldlib2/tests/ui/main.rs), under a heading with the Java class |
| Binary NBT | Files and packets are JSON values. **A file the Java mod saved as `.nbt` cannot be opened** |
