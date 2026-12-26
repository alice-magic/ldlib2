# The seam: a Horizon mod around LDLib2

The library never touches the game. It *asks* through a trait you implement, and it is *told* through methods you call.
This page has both lists, a complete seam to copy, and what Horizon does not allow.

- [The shape](#the-shape) · [Two crates, the same names](#two-crates-the-same-names)
- [What you implement](#what-you-implement): [Platform](#platform) · [Game](#game) · [GuiHost](#guihost) · [FontHost](#fonthost) · [ClientHost](#clienthost) · [ServerHost](#serverhost)
- [What you call](#what-you-call): [on a client](#on-a-client) · [input](#input) · [on a server](#on-a-server)
- [A complete client seam](#a-complete-client-seam) · [Drawing a frame](#drawing-a-frame) · [What Horizon can draw](#what-horizon-can-draw)
- [Menus](#menus) · [Networking](#networking) · [Block entities](#block-entities)
- [What a wasm mod cannot do](#what-a-wasm-mod-cannot-do) · [Rules that will bite](#rules-that-will-bite) · [What was dropped](#what-was-dropped)

Java: `ClientProxy`, `ClientEventListener`, `CommonProxy`, `CommonListeners`, `Platform`. Rust:
[`client/mod.rs`](../crates/ldlib2/src/client/mod.rs) and [`core.rs`](../crates/ldlib2/src/core.rs), whose headers are the
source of the tables here.

## The shape

| | A client | A server |
|---|---|---|
| What the library asks of the game: **you implement** | [`ClientHost`](../crates/ldlib2/src/client/mod.rs) | [`ServerHost`](../crates/ldlib2/src/core.rs) |
| What the game asks of the library: **you call** | [`Client`](../crates/ldlib2/src/client/mod.rs) | [`Server`](../crates/ldlib2/src/core.rs) |
| What can be typed | `Commands`, over a `Client` | `Commands`, over a `CommandSource` |
| Menus | an [`LDMenuTypes`](../crates/ldlib2/src/gui/factory.rs) of its own | another, with the same in it |

In Java this is some thirty static fields and a listener that a loader finds. Here it is two values you own. A game that
is both sides, as in single player, has one of each. Nothing asks "which side am I on?": whoever has a `Server` is on
the server.

```text
Horizon hook ──► your Hooks impl ──► Client / Server ──► ClientFrame, UiPacket, … ──► your code ──► Horizon host
                                          │
                                          └── asks ──► your ClientHost (answers from what was read earlier)
```

## Two crates, the same names

`ldlib2` and `mod_api` both have a `ClientHost` and a `ServerHost`, and they are opposite things:

| | Who implements it | Lifetime |
|---|---|---|
| `mod_api::ClientHost` | the game | lent to one hook, as `&dyn` or `&mut dyn` |
| `ldlib2::client::ClientHost` | **you** | `Clone + 'static`: `Client::new` copies it and keeps it |

So your host cannot hold the game's. It is a handle to what you **read from the game beforehand**, and the library is
answered from that. This decides how the whole seam looks:

| Changes | Read it in |
|---|---|
| with the resource packs: stylesheets, shaders, letter widths, translations | `client_setup`, `client_resources_reloaded` |
| in any frame: time, GUI scale, window size | every hook that ticks or draws |
| Something the library *tells* the game: a sound, a link to open | keep it in a queue, and do it in `client_tick_post` |

## What you implement

A client host is five traits. Every method not marked **required** has an answer for a game that cannot do it, so begin
with little.

### Platform

[`core.rs`](../crates/ldlib2/src/core.rs). Java: `Platform`, `LDLib2.isDevEnv`. Both hosts have it.

| Method | Java | Default | |
|---|---|---|---|
| `is_developing` | `isDevEnv` | `false` | True registers `ldlib2_font` and lets `Server::add_menu_test` add tests |
| `is_mod_loaded(id)` | `isModLoaded` | `false` | For registrations that name a mod |

### Game

[`gui/ui/elements/mod.rs`](../crates/ldlib2/src/gui/ui/elements/mod.rs). What elements ask. `()` implements it, which is
what a server uses.

| Method | Java | Default | Without it |
|---|---|---|---|
| `text_width(text, style)` | `Font.getSplitter().stringWidth` | `0.0` | Every label is empty in layout. Answer this one |
| `line_height` | `Font.lineHeight` | `9.0` | |
| `localization` | `I18n` | empty | Keys are shown as they are |
| `gui_scale` | `Window.getGuiScale` | `1.0` | |
| `decimal_separator` | `DecimalFormatSymbols` | `.` | |
| `clipboard`, `set_clipboard` | `KeyboardHandler`, `ClipboardManager` | nothing | Copy and paste do nothing. **A wasm mod has no clipboard** |
| `play_sound` | `UISoundUtils.playSound` | nothing | Buttons are silent |
| `item_tooltips`, `fluid`, `first_item_of` | `DrawerHelper`, `FluidHelper`, tags | nothing | Slots have no tooltip |
| `registry(kind)` | `BuiltInRegistries` | empty | Pickers for blocks and items are empty |
| `template(path)` | `UIResource.getResource` | `None` | `UITemplateElement` is empty |
| `open_folder`, `pick_folder`, `pick_resource` | the platform, TinyFD, `ResourceInstance` | nothing | Editor only |

### GuiHost

[`gui/ui/rendering.rs`](../crates/ldlib2/src/gui/ui/rendering.rs). What drawing asks. Six are **required**, and three of
them may say `None`.

| Method | Java | |
|---|---|---|
| `image_size(location)` **required** | `ITextureSize` | `None` draws the missing image |
| `atlas_sprite(location)` **required** | `GuiSpriteManager.getSprite` | For `vanilla-sprite(…)` |
| `resource(provider, path)` **required** | `TexturesResource.getResource` | For `built-in(ui-gdp:BORDER)` and `file(…)` |
| `line_height`, `text_width(text)` **required** | `Font` | |
| `split_lines(text, width)` **required** | `StringSplitter.splitLines` | |
| `styled_width` | bold adds one to each letter | |
| `glyphs` | `LDLibFonts.drawText` | `Client` answers it itself |

[`AssetImages`](../crates/ldlib2/src/gui/texture.rs) answers the first two from files, for a host that has a disk.

### FontHost

[`client/font/source.rs`](../crates/ldlib2/src/client/font/source.rs). What opening a font takes: `sheet` (an image's
alpha), `hex` (Unifont), `face` (an outline font, Java's FreeType), `definitions` (`assets/*/font/*.json`) and `options`.

`impl FontHost for MyHost {}` is enough if the game draws the text. Say so with `FontRenderMode::Vanilla`, and text
arrives as `HostContent::Text`. In any other mode it arrives as glyphs in images that you have to upload.

### ClientHost

[`client/mod.rs`](../crates/ldlib2/src/client/mod.rs). `Platform + Game + GuiHost + FontHost`, and:

| Method | Java | |
|---|---|---|
| `read_file(namespace, path)` | `ResourceManager.getResource` | A text file, such as `shaders/core/fbm.json` of `ldlib2` |
| `stylesheet_files()` | `FileToIdConverter.listMatchingResources("lss")` | Location and text of every `.lss`: `("ldlib2:lss/dusk.lss", "…")` |
| `now()` | `System.nanoTime` | Added after `1f3b349`. `Instant::now()` unless you say otherwise, **which panics in a wasm**. Give it the clock that you give `Client` |

### ServerHost

[`core.rs`](../crates/ldlib2/src/core.rs). `Platform`, and six with defaults:

| Method | Java | Used by |
|---|---|---|
| `is_singleplayer` | `isSingleplayer` | Whether `/ldlib2_ui_editor` exists |
| `open_ui(player, id)` | `PlayerUIMenuType.openUI` | Commands that open a UI. Answer it with [`LDMenuTypes::player_ui`](../crates/ldlib2/src/gui/factory.rs) |
| `block_entity(level, pos)` | `BlockEntity.saveWithoutMetadata` | `/ldlib2_utils copy_block_tag` |
| `entity(caller, selector)` | `EntityArgument`, `saveWithoutId` | `/ldlib2_utils copy_entity_tag` |
| `offer_text(caller, text)` | `ClickEvent.COPY_TO_CLIPBOARD` | Both. False prints the text instead |
| `set_changed(level, pos)` | `BlockEntity.setChanged` | [`async`](../crates/ldlib2/src/async.rs) |

> `/ldlib2_utils` asks for no permission, as in Java: whoever can type can read what is in any block or entity. Do not
> register it on a server where that matters.

## What you call

The Horizon column names the hook of the pinned SDK (`c666da0`) that fits. The hooks and their signatures were read in
the SDK. Which calls have run in a game is what
[`crates/ldlib2-mod`](../crates/ldlib2-mod/src/lib.rs) says of itself.

### On a client

| When | Call | In Java | Horizon hook |
|---|---|---|---|
| the game starts | `Client::new`, then `Client::reload`. `EditorSettings` with `Client::config` in it, if there are files | the constructor of `ClientProxy` | `client_setup`. It comes after the first resources are there |
| resource packs were loaded | `Client::reload` | `RegisterClientReloadListenersEvent`, `RegisterShadersEvent` | `client_resources_reloaded`. **Not** called for the first load |
| a menu arrives | `LDMenuTypes::read`, then `Client::open_menu` | `RegisterMenuScreensEvent` | see [Menus](#menus) |
| every tick | `Client::tick` | `ClientTickEvent.Post` | `client_tick_post`. It also runs when paused and on the title screen |
| the HUD is drawn | `Client::draw_huds` | `RegisterGuiLayersEvent` | `register_gui_layers` with one layer, and `gui_layer_draw` for its id |
| a screen is drawn | `Client::draw_screen` | `ScreenEvent.Render` | `screen_render_post`, if `mod_screen()` is yours |
| the frame is over | `Client::end_frame` | `RenderFrameEvent.Post` | `gui_render_post`, which can still draw. `render_frame_post` cannot |
| a command is typed | `Commands::run` | `RegisterClientCommandsEvent` | `register_client_commands` for the usages, and `command` |
| a block is drawn | `BlockRenderers::at` | `EntityRenderersEvent`, `ModelEvent` | `block_entity_submit`, for a block entity of yours |
| the game ends | `Client::close` | `GameShuttingDownEvent` | `client_stopping`, or `game_shutting_down` |

Call `end_frame` in every frame that calls either `draw_…`, also when there are no windows. It lets go of what the frame
used: without it a `Scene` gets another image each time.

`open_screen` in the library does not open a screen in the game. Open Horizon's with `mod_screen_open(ID)` as well, and
close either when the other is gone.

### Input

These are methods of the [`ModularUI`](../crates/ldlib2/src/gui/ui/widget.rs) on the screen, `Client::screen()`. In Java
they are `ModularUI.getWidget()`, which a `Screen` had as a child.

| Call | Horizon hook | Note |
|---|---|---|
| `mouse_moved(position)` | `screen_pointer_motion`, or before drawing from `screen.mouse` | GUI pixels, as `ScreenView::mouse` has them |
| `mouse_moved` while a button is held | `screen_mouse_dragged_pre` | |
| `mouse_pressed(position, button)` | `screen_mouse_button_pressed_pre` | GLFW's button numbers on both sides |
| `mouse_released(position, button, now)` | `screen_mouse_button_released_pre` | `now` tells a double click |
| `mouse_scrolled(position, delta)` | `screen_mouse_scrolled_pre` | `event.scroll` is `[f64; 2]` |
| `set_modifiers(modifiers)` | any of these | [`client::window::modifiers(bits)`](../crates/ldlib2/src/client/window.rs) reads GLFW's bits |
| `key_pressed(key, scan, modifiers)`, `key_released` | `screen_key_pressed_pre`, `screen_key_released_pre` | **Horizon says a name** (`key.keyboard.e`) **and the library takes GLFW's number**. You need a table |
| `char_typed(char)` | `screen_char_typed_pre` | |
| `files_dropped(position, files)` | `screen_files_dropped` | |

Return `Flow::Cancel` for what the UI took, or the game acts on it as well. Escape is the game's: it closes a mod screen,
and `Client::close_screen` has to follow.

### On a server

| When | Call | In Java | Horizon hook |
|---|---|---|---|
| a server is about to start | `Server::new` | `CommonProxy`, `ServerAboutToStartEvent` | `server_about_to_start` |
| every tick | `Server::tick`, and [`SyncPacketBatch`](../crates/ldlib2/src/syncdata/holder.rs) for what is synced | the clock of `AsyncThreadData` | `server_tick`, in the phase `ServerTickEnd` |
| a command is typed | `Server::run`, `Server::suggest` | `RegisterCommandsEvent` | `register_commands`, and `run_mod_command` |
| a call of a client arrives | `RpcPackets::receive` of `Server::packets` | `RegisterPayloadHandlersEvent` | a payload handler: see [Networking](#networking) |
| a level is unloaded | `Server::unload_level` | `LevelEvent.Unload` | `level_unload`. **It fires after the last save**, and the library wants to be called before it. Call it in `server_stopping` for what still has to be saved |
| the server stops | `Server::close` | `ServerStoppingEvent`, `ServerStoppedEvent` | `server_stopping` |

A server that answers nothing is still a server. This adds a packet and a command to one:

```rust
use ldlib2::client::commands::Command;
use ldlib2::core::{Caller, CommandSource, Platform, Server, ServerHost};
use ldlib2::syncdata::RpcSender;
use serde_json::json;

struct Game;

impl Platform for Game {}

impl ServerHost for Game {}

#[test]
fn a_mod_adds_to_a_server() {
    let mut server = Server::new(Game);
    let is_new = server
        .packets
        .register("mymod:greet", 1, |sender: RpcSender, arguments| {
            println!("{:?} says {}", sender.player(), arguments[0]);
        });
    assert!(is_new);
    let bytes = server
        .packets
        .call("mymod:greet", &[json!("hello")])
        .unwrap();
    let sender = RpcSender::Client {
        player: uuid::Uuid::from_u128(1),
    };
    assert_eq!(server.packets.receive(sender, &bytes), Ok(()));

    let here = |source: &mut CommandSource| Ok(source.caller.level.clone());
    server.commands.add(Command::leaf("where", here));
    let caller = Caller {
        level: "minecraft:overworld".to_owned(),
        ..Caller::default()
    };
    assert_eq!(server.run(caller, "where").unwrap(), "minecraft:overworld");
}
```

`Command` is a tree of words with one text at the end where a command takes one. Horizon's own `Command` is a usage
string: register the first word, and hand the rest of the line to `run`.

## A complete client seam

One file. It opens a UI over the world, draws its flat colours and text, and takes clicks. It compiles against the SDK
at `c666da0` for the desktop and for wasm. `unverified`: it was not run in a game. The seam of this repository is
[`crates/ldlib2-mod/src`](../crates/ldlib2-mod/src/lib.rs), which also has the HUD, commands, the wheel and round
corners. The keyboard is in neither.

**1. The host.** What the game was asked beforehand, and the library's questions answered from it.

```rust
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use ldlib2::client::config::FontRenderMode;
use ldlib2::client::font::source::FontHost;
use ldlib2::client::window::modifiers;
use ldlib2::client::{Client, ClientFrame};
use ldlib2::core::Platform;
use ldlib2::gui::texture::AtlasSprite;
use ldlib2::gui::ui::elements::Game;
use ldlib2::gui::ui::rendering::batch::{HostContent, Material, Step};
use ldlib2::gui::ui::rendering::{FrameInput, GuiHost, Surface};
use ldlib2::gui::ui::style::values::Texture;
use ldlib2::gui::ui::widget::{ModularUI, UI};
use ldlib2::math::Size;
use ldlib2::utils::Rng;
use ldlib2::utils::xml::TextStyle;
use mod_api::*;

const ID: &str = "mymod";

/// What was read from the game while a hook lent it.
#[derive(Default)]
struct Seen {
    files: RefCell<BTreeMap<(String, String), String>>,
    sheets: RefCell<Vec<(String, String)>>,
    advances: RefCell<BTreeMap<char, f32>>,
    gui_scale: Cell<f32>,
    window: Cell<Size>,
}

/// The library copies its host and keeps it, so it is a handle.
#[derive(Clone, Default)]
struct GameHost(Rc<Seen>);

impl GameHost {
    /// Reads the resource packs. From `client_setup` and `client_resources_reloaded`.
    fn read(&self, host: &dyn mod_api::ClientHost) {
        let assets = PackType::ClientResources;
        let text = |id: &Identifier| String::from_utf8(host.resource(assets, id)?).ok();
        let mut sheets = Vec::new();
        for id in host.list_resources(assets, "lss", ".lss") {
            sheets.extend(text(&id).map(|text| (id.to_string(), text)));
        }
        self.0.sheets.replace(sheets);
        let mut files = BTreeMap::new();
        for id in host.list_resources(assets, "shaders", "") {
            let key = (id.namespace().to_owned(), id.path().to_owned());
            files.extend(text(&id).map(|text| (key, text)));
        }
        self.0.files.replace(files);
        let mut advances = BTreeMap::new();
        for letter in ' '..='~' {
            if let Ok(width) = host.text_width(&Text::literal(letter.to_string())) {
                advances.insert(letter, width as f32);
            }
        }
        self.0.advances.replace(advances);
    }

    /// What may differ in every frame. From every hook that draws or ticks.
    fn follow(&self, host: &dyn mod_api::ClientHost) -> Instant {
        self.0.gui_scale.set(host.gui_scale().unwrap_or(1) as f32);
        if let Some([width, height]) = host.window_size() {
            self.0.window.set(Size::of(width as i32, height as i32));
        }
        clock(host.millis())
    }

    fn surface(&self) -> Surface {
        Surface::new("window", self.0.window.get(), self.0.gui_scale.get())
    }

    fn width(&self, text: &str) -> f32 {
        let advances = self.0.advances.borrow();
        text.chars()
            .map(|letter| advances.get(&letter).copied().unwrap_or(6.0))
            .sum()
    }
}

impl Platform for GameHost {}

impl Game for GameHost {
    fn text_width(&self, text: &str, _: &TextStyle) -> f32 {
        self.width(text)
    }

    fn gui_scale(&self) -> f32 {
        self.0.gui_scale.get()
    }
}

impl GuiHost for GameHost {
    fn image_size(&self, _location: &str) -> Option<Size> {
        None
    }

    fn atlas_sprite(&self, _location: &str) -> Option<AtlasSprite> {
        None
    }

    fn resource(&self, _provider: &str, _path: &str) -> Option<Texture> {
        None
    }

    fn line_height(&self) -> f32 {
        9.0
    }

    fn text_width(&self, text: &str) -> f32 {
        self.width(text)
    }

    fn split_lines(&self, text: &str, _width: f32) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }
}

impl FontHost for GameHost {}

impl ldlib2::client::ClientHost for GameHost {
    fn read_file(&self, namespace: &str, path: &str) -> Option<String> {
        let key = (namespace.to_owned(), path.to_owned());
        self.0.files.borrow().get(&key).cloned()
    }

    fn stylesheet_files(&self) -> Vec<(String, String)> {
        self.0.sheets.borrow().clone()
    }
}
```

A width is measured letter by letter because the library takes the width of a text to be the sum of the widths of its
letters. `split_lines` here only knows line breaks: a real one breaks between words.

**2. The client, and a clock.**

```rust
thread_local! {
    static CLIENT: RefCell<Option<(GameHost, Client)>> = const { RefCell::new(None) };
}

#[cfg(not(target_arch = "wasm32"))]
fn clock(millis: u64) -> Instant {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *START.get_or_init(Instant::now) + Duration::from_millis(millis)
}

#[cfg(target_arch = "wasm32")]
fn clock(millis: u64) -> Instant {
    // SAFETY: std's `Instant` on wasm32-unknown-unknown is a `Duration`, and zero is one.
    let start: Instant = unsafe { std::mem::zeroed() };
    start + Duration::from_millis(millis)
}

fn with_client<R>(run: impl FnOnce(&GameHost, &mut Client) -> R) -> Option<R> {
    CLIENT.with_borrow_mut(|own| own.as_mut().map(|(host, client)| run(host, client)))
}

/// Does something to the UI on our screen, and keeps it from the game. The UI is a handle, and is used outside of
/// [`with_client`], for a listener may call that.
fn input(host: &dyn mod_api::ClientHost, act: impl FnOnce(&ModularUI, Instant)) -> Flow {
    if host.mod_screen() != Some(ID) {
        return Flow::Continue;
    }
    let screen = with_client(|own, client| Some((client.screen()?.clone(), own.follow(host))));
    let Some((ui, now)) = screen.flatten() else {
        return Flow::Continue;
    };
    act(&ui, now);
    Flow::Cancel
}

/// Opens a UI over the world. From any hook with a `&mut dyn ClientHost`, such as `command`.
pub fn open(host: &mut dyn mod_api::ClientHost, make: impl FnOnce(&Client) -> UI) -> bool {
    if !host.mod_screen_open(ID) {
        return false; // another screen is open
    }
    with_client(|own, client| {
        let now = own.follow(host);
        let ui = make(client);
        client.open_screen(ui, now);
    })
    .is_some()
}
```

The library is made of `Rc`s and a mod has to be `Send + Sync`, so the client is in a `thread_local!` and not in `Mod`.
All client hooks run on one thread. In a wasm, also call `wasm_bindgen::host::stir(host.millis())` in every tick: see
[getting-started.md](getting-started.md#the-mod-crate).

**3. The hooks.**

```rust
#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn client_setup(&self, host: &mut dyn mod_api::ClientHost, _: &mut ClientSetupEvent) {
        let own = GameHost::default();
        own.read(host);
        let mut client = Client::new(own.clone(), Rng::from_seed(host.millis()));
        // The game draws the text: glyphs of our own need a `FontHost` and a texture for each page.
        let mut font = client.config.font();
        font.font_render_mode = FontRenderMode::Vanilla;
        client.config.set_font(&font);
        for font in client.reload() {
            log::warn!("{font} is no font");
        }
        CLIENT.set(Some((own, client)));
    }

    fn client_resources_reloaded(
        &self,
        host: &mut dyn mod_api::ClientHost,
        _: &mut ClientResourcesReloadedEvent,
    ) {
        with_client(|own, client| {
            own.read(host);
            client.reload();
        });
    }

    fn client_tick_post(&self, host: &mut dyn mod_api::ClientHost, _: &mut ClientTickPostEvent) {
        let is_shown = host.mod_screen() == Some(ID);
        let is_open = with_client(|own, client| {
            let now = own.follow(host);
            // Escape closed the game's screen: close ours.
            if !is_shown {
                client.close_screen();
            }
            client.tick(now);
            client.screen().is_some()
        });
        if is_shown && is_open == Some(false) {
            host.mod_screen_close(ID);
        }
    }

    fn screen_render_post(
        &self,
        host: &dyn mod_api::ClientHost,
        event: &mut ScreenRenderPostEvent<'_>,
    ) {
        if host.mod_screen() != Some(ID) {
            return;
        }
        let input = FrameInput {
            mouse: event.screen.mouse.into(),
            partial_tick: event.screen.partial_tick,
            ..FrameInput::default()
        };
        let frame = with_client(|own, client| {
            let now = own.follow(host);
            if let Some(ui) = client.screen() {
                ui.mouse_moved(input.mouse);
            }
            client.draw_screen(own.surface(), input, now, true).1
        });
        if let Some(frame) = frame {
            paint(event.draw, &frame);
        }
    }

    fn screen_mouse_button_pressed_pre(
        &self,
        host: &dyn mod_api::ClientHost,
        event: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        let (at, button, bits) = (event.screen.mouse, event.button, event.modifiers);
        input(host, |ui, _| {
            ui.set_modifiers(modifiers(bits as i32));
            ui.mouse_pressed(at.into(), button);
        })
    }

    /// A click is a press and a release.
    fn screen_mouse_button_released_pre(
        &self,
        host: &dyn mod_api::ClientHost,
        event: &mut ScreenMouseButtonReleasedPreEvent<'_>,
    ) -> Flow {
        let (at, button) = (event.screen.mouse, event.button);
        input(host, |ui, now| {
            ui.mouse_released(at.into(), button, now);
        })
    }

    /// The end of every frame, with a screen or without.
    fn gui_render_post(&self, host: &dyn mod_api::ClientHost, event: &mut GuiRenderPostEvent<'_>) {
        let has_screen = host.mod_screen() == Some(ID);
        let overlay = with_client(|own, client| {
            let now = own.follow(host);
            let input = FrameInput::default();
            client
                .end_frame(&own.surface(), input, now, true, has_screen)
                .0
        });
        if let Some(overlay) = overlay {
            paint(event.batch, &overlay);
        }
    }

    fn client_stopping(&self, _: &mut dyn mod_api::ClientHost, _: &mut ClientStoppingEvent) {
        with_client(|_, client| client.close());
    }
}
```

Then, from a command or a key:

```text
open(host, |client| first_ui(&client.kit));                         // the function of getting-started.md
open(host, |client| client.load_ui(XML).expect("it is XML"));       // or a file
```

## Drawing a frame

`draw_huds`, `draw_screen` and `end_frame` return data and draw nothing. A `ClientFrame` is followed in this order:

| | What | Do |
|---|---|---|
| 1 | `dropped` | Let go of these glyph images. First, for an upload may use the name again |
| 2 | `uploads` | Write these pixels into glyph images, by `PageId::name` |
| 3 | `scenes` | Draw each [`ScenePass`](../crates/ldlib2/src/client/scene.rs) on an image of its own, named `target` |
| 4 | `list` | Follow the steps of the [`DrawList`](../crates/ldlib2/src/gui/ui/rendering/batch.rs) |

A step is one of three:

| `Step` | Java | |
|---|---|---|
| `Draw(batch)` | one draw call of `UIDrawBatcher` | A `material`, a range of `indices`, `base_vertex`, and a `scissor` **in framebuffer pixels** |
| `Host(draw)` | `GuiGraphics.drawString`, `DrawerHelper.drawItemStack`, `drawFluidForGui` | Text, an item or a fluid that only the game can draw, with a pose |
| `Target { target, clear }` | `RenderTarget.bindWrite` | Draw on another image from here on: a layer, for opacity and masks |

Positions are in GUI units. `draw_screen` also returns a `CaptureStep`, for elements that show the game behind them, and
`end_frame` a `FrameEnd` with more of these and a frame for each window.

This is the last part of the seam. It draws one material and text:

```rust
/// Draws what the mod API can: flat colours, and the game's own text.
fn paint(draw: &mut dyn DrawContext, frame: &ClientFrame) {
    let list = &frame.list;
    for step in &list.steps {
        match step {
            Step::Draw(batch) if batch.material == Material::Fill => {
                let format = batch.material.format();
                let vertices = list.vertices(format);
                let corner = |index: u16| {
                    let at = (batch.base_vertex + usize::from(index)) * format.stride();
                    let own = &vertices[at..at + format.stride()];
                    let [r, g, b, a] = [5, 6, 7, 8].map(|i| (own[i] * 255.0).round() as u32);
                    GuiVertex {
                        pos: [own[0], own[1]],
                        argb: a << 24 | r << 16 | g << 8 | b,
                    }
                };
                let indices = &list.indices[batch.indices.clone()];
                let triangles: Vec<_> = indices
                    .chunks_exact(3)
                    .map(|own| [own[0], own[1], own[2]].map(corner))
                    .collect();
                draw.triangles(&triangles);
            }
            Step::Host(own) => {
                if let HostContent::Text {
                    text,
                    position,
                    shadow,
                    ..
                } = &own.content
                {
                    let at = own.pose.transform_point3(position.extend(0.0));
                    draw.text(text, [at.x, at.y], own.color as u32, *shadow);
                }
            }
            // Images, glyphs, shapes, shaders, layers and scenes: see the table below.
            _ => {}
        }
    }
}
```

Vertices are packed `f32`s, and [`VertexFormat::attributes`](../crates/ldlib2/src/gui/ui/rendering/batch.rs) says what is
where: a position (3), a texture coordinate (2) and a colour (4) for `Plain`.

### What Horizon can draw

`mod_api::DrawContext` has coloured triangles, the game's sprites, items, fluids and text, and a clip. It takes neither
textured triangles, nor shaders, nor another render target. So:

| Of the library | With `DrawContext` |
|---|---|
| `Material::Fill` | `triangles` |
| `Material::Sdf`: rounded boxes, most of a theme | `triangles`, if you make the round corners yourself. [`draw.rs`](../crates/ldlib2-mod/src/draw.rs) of `mod-ldlib2` does |
| `batch.scissor` | `push_clip` and `pop_clip`, after dividing by the GUI scale |
| `HostContent::Text` | `text`, or `text_scaled` with the scale of the pose. Not turned |
| `HostContent::Item`, `Fluid` | `item_stack`, `fluid`. `unverified`: the stack has to be turned into Horizon's |
| `Material::Image` | `sprite`. [`draw.rs`](../crates/ldlib2-mod/src/draw.rs) of `mod-ldlib2` cuts each batch into quads and draws each with its own part of the image and its own box, so a nine-sliced sprite is its nine quads |
| `Material::Tiled` | No. It is a sprite whose wrap mode is not `Clamp`, and no theme sets one |
| `Material::Glyphs` | Not as they are: they need the red of an image as opacity. Use `FontRenderMode::Vanilla` |
| `Material::Shader`, `Material::Layer`, `Step::Target` | No |
| `ScenePass` | `draw_scene` draws blocks in a box, and is another camera than the library's. `unverified` |

`create_dynamic_texture` makes images at run time, up to 4 MiB for each mod. Say once in the log what you skip. A UI that
is silently missing its pictures costs an afternoon.

## Menus

A UI on both sides. The library builds it, compares and applies its values, and knows its slots. The container itself is
the game's: what is carried, dragging, and the packets for slots.

| When | Call | In Java |
|---|---|---|
| a UI is to be opened, on the server | `LDMenuTypes::open`, then connect its manager | `ServerPlayer.openMenu` |
| that arrives | `LDMenuTypes::read`, connect, `Client::open_menu` | `MenuType.create`, `MenuScreens` |
| the game's menu is made, and in every tick after | give it a slot for each new one of `slots()`, at its `menu_position`, and do not draw it | `addSlot`, `renderSlot` |
| the contents of a slot arrive | `ItemHandlerSlot::set` of the one with that number | `AbstractContainerMenu.setItem` |
| every tick, on the server | `tick_server`. False: close it | `broadcastChanges`, `stillValid` |
| a slot is clicked with shift, on the server | `quick_move(index)`, or `insert(stack, …)` when the game hands you the stack | `quickMoveStack` |
| a packet of a UI arrives | `UiPacket::execute`, with the menu | the same |

You implement [`MenuPlayer`](../crates/ldlib2/src/gui/holder.rs) (`id`, `is_remote`, `inventory`, and three with
defaults) and [`ItemHandler`](../crates/ldlib2/src/misc.rs) for the inventories of the game.

`mod-ldlib2` does not wire menus yet, and neither did we: which Horizon menu to open under the UI is an open question.
Horizon has `mod_screen_open_over_menu`, which shows a mod's screen over an open container without closing it, and
`menu_quick_move`, for the menus of a mod's block entity. `unverified`: a menu of the library's on top of either.

A UI **without item slots** needs no container. Send the `OpenMenu` in a payload, open a plain mod screen, and call
`tick_server` in the server's tick.

## Networking

The library makes bytes and takes bytes. How they travel is yours. Horizon has registered payloads: declare each channel
in `Hooks::register` with `r.payload_handlers()`, on both sides.

| Bytes | Made by | Taken by | Direction |
|---|---|---|---|
| `UiPacket` (three ids: `UiPacket::SYNC`, `RPC_EVENT`, `RPC_RETURN`) | the closure given to `UISyncManager::connect` | `UiPacket::new(id, bytes)`, then `execute(&menu)` | both |
| `OpenMenu` | `LDMenuTypes::open` | `LDMenuTypes::read` | to the client |
| a call of a function by name (`@RPCPacket`) | `RpcPackets::call` | `RpcPackets::receive(sender, &bytes)` | both |
| fields of a block entity | `SyncPacketBatch::send` | `SyncHolder::handle_sync_packet` | to the client |
| a method of a block entity (`@RPCMethod`) | `RpcManagedHolder::encode_rpc` | `handle_rpc_packet` | both |

`rpcToServer`, `rpcToPlayer`, `rpcToAllPlayers` and `rpcToTracking` are one `call` and four ways to send what it gives.

- Take the sender from the connection, never from the bytes.
- From a hook that has only `&dyn ClientHost`, such as every screen hook, use `queue_payload_to_server`.
- A packet of a UI does not say which menu it is for, as in Java. If yours can change quickly, send the container's
  number along and drop what is for the last one.

## Block entities

Put a [`BlockEntityHolder`](../crates/ldlib2/src/syncdata/block_entity.rs) next to each of your block entities. In every
server tick:

1. `batch.sync(&holder, pos, holder.tracking_pos(), false)` for each,
2. `batch.send(|chunk| …watched…, |chunk, packets| …send…)` once.

`save_managed_persistent_data` and `load_managed_persistent_data` go where the game saves and loads, and
`serialize_initial_data` where it tells a client about a chunk. [syncdata.md](syncdata.md) has the rest.

## What a wasm mod cannot do

`cargo test` shows none of this, for tests run natively. The clock, threads, folders and ids were tried in a small module
for `wasm32-unknown-unknown`, built with the pinned Rust 1.99.1 and run outside of the game. The rest is from the source
of `std` and of the SDK.

| | In a wasm | What to do |
|---|---|---|
| `Instant::now()` | **panics**, and a panic disables the mod | Pass a clock made from `mod_api::ClientHost::millis()`, as in the seam |
| `SystemTime::now()` | panics | |
| Threads | `spawn` returns an error | `AsyncThreadData::add` returns it. `SearchEngine::search_word` too, so the searches of pickers and of the asset browser cannot run |
| Files | every `std::fs` call returns an error | Hand [`FileUtility`](../crates/ldlib2/src/utils/files.rs) a [`FileStore`](../crates/ldlib2/src/utils/files.rs) over `mod_api::ClientHost::config_files`, as [`files.rs`](../crates/ldlib2-mod/src/files.rs) does. `config_files` is `WorldOnly`, so install it from a tick, not from `client_setup`. Resources still come through `mod_api::ClientHost::resource` |
| `Uuid::new_v4()` | JavaScript, which is not there. The game refuses a mod with such imports | The workspace's `wasm-bindgen`: see [getting-started.md](getting-started.md#the-mod-crate) |
| The system's clipboard | the calls do not exist in a wasm build | Keep one of your own |

There is no safe way to get a first `Instant` in a wasm. `std` has no constructor but `now`, which is why the seam has an
`unsafe` line. It is right for the Rust that the SDK pins. Look at it again when the pin moves.

Parts of the library called `Instant::now()` themselves at `1f3b349`. They are handed to
[`utils::clock`](../crates/ldlib2/src/utils/clock.rs) instead, which reads what `Client` was given and answers the
epoch on a wasm that has no clock of its own. So these run in a wasm now:

| Where | What it is |
|---|---|
| [`gui/holder.rs`](../crates/ldlib2/src/gui/holder.rs), `ModularUIContainerMenu::new` | **Every menu**, on both sides |
| [`editor/resource/library.rs`](../crates/ldlib2/src/editor/resource/library.rs), `ResourceLibrary` | The editor's resources |
| [`gui/ui/util.rs`](../crates/ldlib2/src/gui/ui/util.rs), `FileNode` | File trees |
| [`gui/editor`](../crates/ldlib2/src/gui/editor/mod.rs) | The previews of the UI editor |

What is left is [`client/mod.rs`](../crates/ldlib2/src/client/mod.rs), `open_screen_test`, whose `ClientHost::now`
defaults to `Instant::now()` — a mod overrides it, as the seam does. And [`uitest`](../crates/ldlib2/src/uitest/mod.rs),
which is native anyway.

So for a wasm mod: the clock stops nothing any more — screens, HUDs, commands, stylesheets, synced fields, menus and
the editor all run. Node graphs need ids, for each element has one.

## Rules that will bite

| Rule | Why |
|---|---|
| Do not call into your `with_client` from a listener that runs inside it | It is a `RefCell`, and borrowing it twice panics. Clone the `ModularUI` out, which is a handle, and call it afterwards. `Client::tick` runs listeners too |
| Do not call the game while you hold the client, if that can fire one of your hooks | The same. The book says that a hook can fire again inside the same mod |
| Keep `Client` and `Server` in two `thread_local!`s | In single player one mod instance serves both |
| Dropping a [`Subscription`](../crates/ldlib2/src/syncdata/subscription.rs) does **not** unsubscribe | As in Java. Call `unsubscribe()` |
| Give one clock to everything | `now` of `tick`, `draw_screen`, `mouse_released` and `ClientHost::now` are compared with each other |
| Build the UI when it is opened | As in Java: at startup there are no stylesheets yet |
| Set the font mode before the first frame | A setting counts from the next `Client::tick` |

## What was dropped

| Java | Here |
|---|---|
| `LDLib2.isClient`, `isServer`, `isRemote` | Which value you have |
| `serverSafe`, `isServerNotSafe`, `SERVER_REGISTRY_ACCESS` | A `Server` is there from when the game's starts until it stops |
| `ClientProxy.getProvider`, the button in the config screen, the menu screens | A line each in a host |
| `onLoadBuiltinEditorResource` | [`ResourceKind::built_in`](../crates/ldlib2/src/editor/resource/kind.rs) |
| `plugin` (`@LDLibPlugin`, `ILDLibPlugin`) | The line after `Client::new` or `Server::new` |
| `integration` | JEI, REI, EMI and KubeJS are mods for the JVM |
| `core.mixins`, 61 files | A host that is asked and calls. The table for each is in the header of [`core.rs`](../crates/ldlib2/src/core.rs) |
| `BLOCKS`, `ITEMS`, the creative tab | The `test` package's |
