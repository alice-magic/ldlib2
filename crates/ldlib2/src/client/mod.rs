//! `com.lowdragmc.lowdraglib2.client` — the half of the library that is about the game, and where the game
//! comes in.
//!
//! # The game is one trait, and the client one value
//!
//! Everywhere else in this crate Minecraft was kept out by asking for a little at a time: a width function here,
//! a trait of six methods there. Here is where all of that lands. There are two sides to it:
//!
//! - [`ClientHost`] is what the library asks of the game. It adds little of its own. Mostly it says that whoever
//!   runs a client answers [`Game`], what elements ask; [`GuiHost`], what drawing asks; and [`FontHost`], what
//!   opening a font takes. They stay three traits, for a server has the first and a test only the second. What it
//!   shares with a [`ServerHost`](crate::core::ServerHost) is [`Platform`].
//! - [`Client`] is what the game asks of the library. It holds what are thirty static fields in Java, and each of
//!   its methods is one of the events `ClientProxy` and `ClientEventListener` listen to.
//!
//! So `ClientProxy` is no listener that a loader finds, but [`Client::new`]; and what it registers with NeoForge
//! are fields to add to. There can be two clients, as in the tests. A server is a [`Server`](crate::core::Server),
//! which is made the same way.
//!
//! # What `mod-ldlib2` implements
//!
//! [`ClientHost`], and a call for each of these:
//!
//! | When | Call | In Java |
//! |---|---|---|
//! | the game starts | [`Client::new`], and [`EditorSettings`] with [`Client::config`] in it | the constructor of `ClientProxy` |
//! | resource packs were loaded | [`Client::reload`] | `RegisterClientReloadListenersEvent`, `RegisterShadersEvent` |
//! | a menu arrives | [`LDMenuTypes::read`](crate::gui::factory::LDMenuTypes::read), and [`Client::open_menu`] | `RegisterMenuScreensEvent` |
//! | every tick | [`Client::tick`] | `ClientTickEvent.Post` |
//! | the HUD is drawn | [`Client::draw_huds`] | `RegisterGuiLayersEvent` |
//! | a screen is drawn | [`Client::draw_screen`] | `ScreenEvent.Render` |
//! | the frame is over | [`Client::end_frame`] | `RenderFrameEvent.Post` |
//! | a command is typed | [`Commands::run`] | `RegisterClientCommandsEvent` |
//! | a block is drawn | [`BlockRenderers::at`] | `EntityRenderersEvent`, `ModelEvent` |
//! | the game ends | [`Client::close`] | `GameShuttingDownEvent` |
//!
//! What it gets for each frame is a [`ClientFrame`], and what to do with it, in this order: write the
//! [uploads](ClientFrame::uploads) into their images, draw the [scenes](ClientFrame::scenes) on theirs, and then
//! follow the [list](ClientFrame::list). None of these is a device's.
//!
//! # What is where
//!
//! | File | Java |
//! |---|---|
//! | here | `ClientProxy`, `ClientEventListener` |
//! | [`config`] | `LDLibClientConfig` |
//! | [`commands`] | `ClientCommands` |
//! | [`capture`] | `GameFrameCapture`, `RenderTargetScope` |
//! | [`font`] | `font/` |
//! | [`renderer`] | `renderer/` and `model/` |
//! | [`scene`] | `scene/`, and of `utils/` what is about the world: `RenderBufferUtils`, `MeshDataSorter`, `glu` |
//! | [`shader`] | `shader/` |
//! | [`window`] | `window/`, and `gui.ui.window.ModularUIWindow` |
//! | [`hud`] | `gui.hud`, `LDFontStatsOverlay` |
//! | [`paint`] | `drawBackgroundAdditional` of the elements |
//!
//! The big Java packages are a file each, for without the calls into the game there is one idea in each. The
//! font package is a folder: it has a distance transform, a packer and three file formats in it that do not know
//! of each other.
//!
//! # What was dropped
//!
//! - The rest of `RenderBufferUtils`. Cylinders, cones, rings and balls are the
//!   [gizmo's](crate::editor::ui::scene::gizmo) and are with it, and the lines of a graph are with
//!   [that](crate::nodegraph::gui::draw).
//! - `ClientProxy.getProvider`, the config screen's button, and the menu screens. The first is a field of the
//!   game's, and the others are a line each in the host.
//! - `onLoadBuiltinEditorResource`, which is
//!   [`ResourceKind::built_in`](crate::editor::resource::kind::ResourceKind::built_in).
//! - `CursorOverlay`, which is the UI tests'.
//!
//! Of the small packages around this one:
//!
//! - `registry` finds classes by an annotation and has a map of them. Each map of a client is where it is used:
//!   [`ElementRegistry`], [`RendererRegistry`](renderer::RendererRegistry), and
//!   [`Toolkit::register`] for what is built in. The plain one is in [`registry`](crate::registry).
//! - `gui.event` and `gui.slot` are about menus, and are with [them](crate::gui::holder) and in
//!   [`gui::slot`](crate::gui::slot).
//! - `plugin`, `integration` and `core.mixins` are in [`core`](crate::core), which says what became of them.
//!
//! `networking` is [a module of its own](crate::networking).
//!
//! [`EditorSettings`]: crate::editor::settings::EditorSettings
//! [`BlockRenderers::at`]: renderer::BlockRenderers::at

pub mod capture;
pub mod commands;
pub mod config;
pub mod font;
pub mod hud;
pub mod paint;
pub mod renderer;
pub mod scene;
pub mod shader;
pub mod window;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

use self::capture::{CaptureStep, GameFrame};
use self::commands::Commands;
use self::config::ClientConfig;
use self::font::Fonts;
use self::font::atlas::{AtlasUpload, PageId};
use self::font::source::FontHost;
use self::hud::{Huds, font_overlay, font_report, show};
use self::paint::Painter;
use self::renderer::BlockRenderers;
use self::scene::ScenePass;
use self::shader::ShaderLibrary;
use self::window::{WindowId, Windows};
use crate::core::Platform;
use crate::gui::editor::EditorTools;
use crate::gui::holder::ModularUIContainerMenu;
use crate::gui::texture::AtlasSprite;
use crate::gui::ui::elements::{Game, Toolkit};
use crate::gui::ui::rendering::batch::{DrawList, Material, Mesh};
use crate::gui::ui::rendering::{FrameInput, GuiContext, GuiHost, Surface, TextDraw};
use crate::gui::ui::style::engine::StylesheetManager;
use crate::gui::ui::style::properties::PropertyRegistry;
use crate::gui::ui::style::values::Texture;
use crate::utils::clock;
use crate::gui::ui::widget::{ElementRegistry, ModularUI, UI, UIElement};
use crate::math::Size;
use crate::utils::Rng;
use crate::utils::xml::TextStyle;

/// What a client asks of the game. See [the module](self).
pub trait ClientHost: Platform + Game + GuiHost + FontHost {
    /// `ResourceManager.getResource`, of a text file: `shaders/core/fbm.json` of `ldlib2`. With
    /// [`AssetFiles`](crate::utils::assets::AssetFiles) that is [`read_asset`](shader::read_asset).
    fn read_file(&self, _namespace: &str, _path: &str) -> Option<String> {
        None
    }

    /// `FileToIdConverter.listMatchingResources("lss")` — every stylesheet, as its location and its text.
    fn stylesheet_files(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    /// `System.nanoTime`, for what is opened by a command and is handed no time. It has to be the clock of the
    /// `now` that the methods of [`Client`] take. A wasm has no clock of its own, and [`Instant::now`] panics there.
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// What to draw a UI with, in one frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClientFrame {
    /// Images of glyphs nobody needs any more. They go first, for one of the uploads may have the same name.
    pub dropped: Vec<PageId>,
    /// What has to be written into images of glyphs.
    pub uploads: Vec<AtlasUpload>,
    /// What has to be drawn on images of its own.
    pub scenes: Vec<ScenePass>,
    /// The frame itself.
    pub list: DrawList,
}

/// What [`Client::end_frame`] leaves to do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameEnd {
    /// What to do about the picture of the game.
    pub captures: Vec<CaptureStep>,
    /// The frame of each window there is something to draw in.
    pub windows: Vec<(WindowId, ClientFrame)>,
}

type ScreenTest = Rc<dyn Fn(&Client) -> UIElement>;

/// The client: `ClientProxy`, `ClientEventListener`, and every `INSTANCE` they have. See [the module](self).
pub struct Client {
    host: Rc<dyn ClientHost>,
    /// To make elements with.
    pub kit: Toolkit,
    /// `LDLib2Registries.UI_ELEMENTS` — those a file can name. A mod adds its own.
    pub elements: Rc<RefCell<ElementRegistry>>,
    /// `StylesheetManager.INSTANCE`.
    pub sheets: Rc<RefCell<StylesheetManager>>,
    /// `LDLibClientConfig`. Shared with the settings that keep it in a file.
    pub config: Rc<ClientConfig>,
    /// `ClientCommands`.
    pub commands: Commands,
    /// `LDLibShaders`.
    pub shaders: ShaderLibrary,
    /// `EntityRenderersEvent.RegisterRenderers` — the blocks that are drawn by something else.
    pub renderers: BlockRenderers,
    /// `OsWindowManager`.
    pub windows: Windows,
    /// `RegisterGuiLayersEvent`.
    pub huds: Huds,
    /// `GameFrameCapture`. Shared with the elements that show the game.
    pub game: Rc<GameFrame>,
    /// How elements are drawn. A mod adds its own.
    pub painter: Painter,
    fonts: RefCell<Fonts>,
    rng: RefCell<Rng>,
    screen: Option<ModularUI>,
    tests: BTreeMap<String, ScreenTest>,
    /// `LDFontStats.enabled`.
    has_overlay: Cell<bool>,
}

/// The [`GuiHost`] of a frame: the game, but for the text.
struct Frame<'c> {
    client: &'c Client,
    now: Instant,
}

impl GuiHost for Frame<'_> {
    fn image_size(&self, location: &str) -> Option<Size> {
        GuiHost::image_size(&*self.client.host, location)
    }

    fn atlas_sprite(&self, location: &str) -> Option<AtlasSprite> {
        self.client.host.atlas_sprite(location)
    }

    fn resource(&self, provider: &str, path: &str) -> Option<Texture> {
        self.client.host.resource(provider, path)
    }

    fn line_height(&self) -> f32 {
        GuiHost::line_height(&*self.client.host)
    }

    fn text_width(&self, text: &str) -> f32 {
        GuiHost::text_width(&*self.client.host, text)
    }

    fn styled_width(&self, text: &str, style: &TextStyle) -> f32 {
        Game::text_width(&*self.client.host, text, style)
    }

    fn split_lines(&self, text: &str, width: f32) -> Vec<String> {
        self.client.host.split_lines(text, width)
    }

    fn glyphs(&self, line: &TextDraw<'_>) -> Option<Vec<(Material, Mesh)>> {
        let mut rng = self.client.rng.borrow_mut();
        let mut fonts = self.client.fonts.borrow_mut();
        fonts.draw(line, self.now, &*self.client.host, &mut rng)
    }
}

impl Client {
    /// `new ClientProxy` and `clientSetup` — with every element of this crate known, and nothing read yet: call
    /// [`Self::reload`] once there are files. The host is copied, so it should be a handle. `rng` is for text
    /// that is another in every frame.
    pub fn new(host: impl ClientHost + Clone + 'static, rng: Rng) -> Self {
        let properties = Rc::new(PropertyRegistry::with_builtins());
        let kit = Toolkit::new(&properties, host.clone());
        let mut elements = ElementRegistry::new(properties);
        kit.register(&mut elements);
        Self {
            commands: Commands::standard(host.is_developing()),
            host: Rc::new(host),
            kit,
            elements: Rc::new(RefCell::new(elements)),
            sheets: Rc::default(),
            config: Rc::default(),
            shaders: ShaderLibrary::default(),
            renderers: BlockRenderers::default(),
            windows: Windows::default(),
            huds: Huds::default(),
            game: Rc::default(),
            painter: Painter::default(),
            fonts: RefCell::default(),
            rng: RefCell::new(rng),
            screen: None,
            tests: BTreeMap::new(),
            has_overlay: Cell::new(false),
        }
    }

    // ---- files ----

    /// `onRegisterClientReloadListenersEvent` — reads the stylesheets, the fonts and the shaders again. Returns
    /// the fonts one of whose files makes no sense.
    pub fn reload(&mut self) -> Vec<String> {
        let files = self.host.stylesheet_files();
        let elements = self.elements.borrow();
        self.sheets
            .borrow_mut()
            .reload(elements.properties(), files);
        drop(elements);
        self.reload_shaders();
        self.fonts.borrow_mut().reload(&*self.host)
    }

    /// `LDLibShaders.reload` and `ShaderManager.reload`. What the host has compiled, it compiles again.
    pub fn reload_shaders(&self) {
        let host = &self.host;
        self.shaders
            .reload(&|namespace, path| host.read_file(namespace, path));
    }

    /// The shader of that name, with what was set for it: see [`ShaderLibrary::get`].
    ///
    /// # Errors
    ///
    /// When there is none.
    pub fn shader(&self, location: &str) -> Result<shader::ShaderHolder, shader::ShaderError> {
        let host = &self.host;
        let read = |namespace: &str, path: &str| host.read_file(namespace, path);
        self.shaders.get(location, &read)
    }

    /// The fonts, to measure with. A host whose game has none answers [`Game::text_width`] by it.
    pub fn text_width(&self, text: &str, style: &TextStyle) -> f32 {
        let mut fonts = self.fonts.borrow_mut();
        fonts.text_width(text, style, &*self.host)
    }

    // ---- UIs ----

    /// `UI.of(xml)` — `None` for a text that is no XML.
    pub fn load_ui(&self, xml: &str) -> Option<UI> {
        self.editor_tools().load_xml(xml)
    }

    /// What the [UI editor](crate::gui::editor) takes. It has the same elements and stylesheets as this.
    pub fn editor_tools(&self) -> EditorTools {
        EditorTools {
            kit: self.kit.clone(),
            elements: Rc::clone(&self.elements),
            sheets: Rc::clone(&self.sheets),
            game: Rc::clone(&self.game),
        }
    }

    /// Runs a UI, and has it follow the stylesheets when they are read again.
    pub fn run(&self, ui: UI, now: Instant) -> ModularUI {
        let ui = ModularUI::new(ui, now);
        self.sheets.borrow_mut().register_engine(ui.styles());
        ui
    }

    /// `setScreen(new ModularUIScreen(ui))` — in place of the screen there is. It is laid out when it is drawn.
    pub fn open_screen(&mut self, ui: UI, now: Instant) -> ModularUI {
        self.close_screen();
        let ui = self.run(ui, now);
        self.screen = Some(ui.clone());
        ui
    }

    /// `setScreen(new ModularUIContainerScreen(menu))` — the UI of a menu, which runs already. Once it was
    /// closed the server has to open another.
    pub fn open_menu(&mut self, menu: &ModularUIContainerMenu) {
        let ui = menu.ui();
        if self.screen.as_ref() == Some(ui) {
            return;
        }
        self.close_screen();
        self.sheets.borrow_mut().register_engine(ui.styles());
        self.screen = Some(ui.clone());
    }

    /// `Screen.onClose`. False when there is none.
    pub fn close_screen(&mut self) -> bool {
        let screen = self.screen.take();
        screen.inspect(ModularUI::close).is_some()
    }

    /// `minecraft.screen`, if it is one of ours.
    pub fn screen(&self) -> Option<&ModularUI> {
        self.screen.as_ref()
    }

    /// `LDLib2Registries.SCREEN_TESTS` — a screen to be opened with `/ldlib2_screen_test`.
    pub fn add_screen_test(&mut self, name: &str, make: impl Fn(&Self) -> UIElement + 'static) {
        self.tests.insert(name.to_owned(), Rc::new(make));
    }

    /// The names of those.
    pub fn screen_tests(&self) -> Vec<String> {
        self.tests.keys().cloned().collect()
    }

    /// Opens one. False when there is none of that name.
    pub fn open_screen_test(&mut self, name: &str) -> bool {
        let Some(make) = self.tests.get(name).cloned() else {
            return false;
        };
        let root = make(self);
        self.open_screen(UI::new(root, Vec::new()), self.host.now());
        true
    }

    /// `LDFontStatsOverlay.toggle`. Whether it is shown now.
    pub fn toggle_font_overlay(&self) -> bool {
        let is_shown = !self.has_overlay.get();
        self.has_overlay.set(is_shown);
        self.fonts.borrow_mut().take_stats();
        is_shown
    }

    // ---- the game's events ----

    /// `onClientTick` — every UI there is goes on by a tick, and the fonts are what is set.
    pub fn tick(&mut self, now: Instant) {
        clock::set(now);
        let windows = self.windows.ids().into_iter();
        let windows = windows.filter_map(|id| Some(self.windows.get(id)?.ui.clone()));
        let screen = self.screen.iter().cloned();
        let all: Vec<_> = self
            .huds
            .shown()
            .into_iter()
            .chain(screen)
            .chain(windows)
            .collect();
        all.iter().for_each(ModularUI::tick);
        let config = self.config.font();
        let mut fonts = self.fonts.borrow_mut();
        fonts.update(&config, &*self.host, now);
    }

    /// `render` of the layers, for the HUD. `surface` is the game's window.
    pub fn draw_huds(&self, surface: Surface, input: FrameInput, now: Instant) -> ClientFrame {
        self.game.set_screen(surface.gui_size());
        self.build(surface, input, now, |context| {
            self.huds.draw(context, &self.painter, now);
        })
    }

    /// `ScreenEvent.Render` — the screen, and before it what to do about the picture of the game it may show.
    /// `is_in_world` is whether there is anything to take one of.
    pub fn draw_screen(
        &self,
        surface: Surface,
        input: FrameInput,
        now: Instant,
        is_in_world: bool,
    ) -> (Option<CaptureStep>, ClientFrame) {
        let copy = self
            .game
            .capture(is_in_world.then_some(surface.framebuffer));
        let frame = self.build(surface, input, now, |context| {
            if let Some(screen) = &self.screen {
                show(context, &self.painter, screen, now);
            }
        });
        (copy, frame)
    }

    /// `RenderFrameEvent.Post` — the windows, after what happened to them, and the readout of the fonts over the
    /// game's. `has_screen` is whether any was drawn, ours or not.
    pub fn end_frame(
        &self,
        surface: &Surface,
        input: FrameInput,
        now: Instant,
        is_in_world: bool,
        has_screen: bool,
    ) -> (ClientFrame, FrameEnd) {
        self.windows.handle_events(surface.gui_scale, now);
        let windows = self.windows.to_draw(surface.gui_scale).into_iter();
        let windows = windows.map(|(id, window, own)| {
            let input = FrameInput {
                mouse: window.ui.pointer(),
                ..input
            };
            let frame = self.build(own, input, now, |context| {
                show(context, &self.painter, &window.ui, now);
            });
            (id, frame)
        });
        let windows = windows.collect();
        let overlay = if self.has_overlay.get() {
            self.draw_overlay(surface, input, now)
        } else {
            ClientFrame::default()
        };
        self.painter.end_frame();
        let framebuffer = is_in_world.then_some(surface.framebuffer);
        let end = FrameEnd {
            captures: self.game.end_frame(framebuffer, has_screen),
            windows,
        };
        (overlay, end)
    }

    /// `LDFontStatsOverlay.render` — about the frame until now, and not about itself.
    fn draw_overlay(&self, surface: &Surface, input: FrameInput, now: Instant) -> ClientFrame {
        let stats = self.fonts.borrow_mut().take_stats();
        let report = font_report(&stats, &self.config.font());
        let ui = font_overlay(&self.kit, &report, now);
        let frame = self.build(surface.clone(), input, now, |context| {
            show(context, &self.painter, &ui, now);
        });
        self.fonts.borrow_mut().take_stats();
        frame
    }

    /// A frame of whatever `draw` draws, with the fonts of this client.
    pub fn build(
        &self,
        surface: Surface,
        input: FrameInput,
        now: Instant,
        draw: impl FnOnce(&mut GuiContext<'_>),
    ) -> ClientFrame {
        clock::set(now);
        let host = Frame { client: self, now };
        let mut context = GuiContext::new(&host, surface, input);
        draw(&mut context);
        let list = context.finish();
        let mut fonts = self.fonts.borrow_mut();
        ClientFrame {
            dropped: fonts.take_dropped(),
            uploads: fonts.take_uploads(),
            scenes: self.painter.take_scenes(),
            list,
        }
    }

    /// `onGameShuttingDown`.
    pub fn close(&mut self) {
        self.windows.close_all();
        self.close_screen();
    }
}

/// A client to try things with, for the tests of this package.
#[cfg(test)]
pub(crate) mod fixture {
    use serde_json::Value;

    use super::font::field::Bitmap;
    use super::font::fixture::TestFonts;
    use super::font::source::FontOptions;
    use super::*;
    use crate::gui::ui::elements::fixture::TestGame;

    /// A game with the letters `a`, `b` and `I`, one stylesheet and one shader.
    #[derive(Clone)]
    pub struct TestClientHost {
        pub game: TestGame,
        pub fonts: TestFonts,
    }

    impl Game for TestClientHost {
        fn text_width(&self, text: &str, style: &TextStyle) -> f32 {
            self.game.text_width(text, style)
        }

        fn clipboard(&self) -> String {
            self.game.clipboard()
        }

        fn set_clipboard(&self, text: &str) {
            self.game.set_clipboard(text);
        }
    }

    impl GuiHost for TestClientHost {
        fn image_size(&self, _: &str) -> Option<Size> {
            None
        }

        fn atlas_sprite(&self, _: &str) -> Option<AtlasSprite> {
            None
        }

        fn resource(&self, _: &str, _: &str) -> Option<Texture> {
            None
        }

        fn line_height(&self) -> f32 {
            9.0
        }

        fn text_width(&self, text: &str) -> f32 {
            self.game.text_width(text, &TextStyle::default())
        }

        fn split_lines(&self, text: &str, _: f32) -> Vec<String> {
            vec![text.to_owned()]
        }
    }

    impl FontHost for TestClientHost {
        fn sheet(&self, location: &str) -> Option<Bitmap> {
            self.fonts.sheet(location)
        }

        fn definitions(&self) -> Vec<(String, Value)> {
            self.fonts.definitions()
        }

        fn options(&self) -> FontOptions {
            self.fonts.options()
        }
    }

    impl Platform for TestClientHost {
        fn is_developing(&self) -> bool {
            true
        }
    }

    impl ClientHost for TestClientHost {
        fn read_file(&self, namespace: &str, path: &str) -> Option<String> {
            let shader = r#"{ "vertex": "test:flat", "fragment": "test:flat", "uniforms": [
                { "name": "Speed", "type": "float", "count": 1, "values": [1] }
            ] }"#;
            let is_known = (namespace, path) == ("test", "shaders/core/flat.json");
            is_known.then(|| shader.to_owned())
        }

        fn stylesheet_files(&self) -> Vec<(String, String)> {
            let sheet = "#title { background: #ff0000ff; width: 30; height: 9; }";
            vec![("test:lss/own.lss".to_owned(), sheet.to_owned())]
        }
    }

    pub fn client() -> Client {
        let host = TestClientHost {
            game: TestGame::default(),
            fonts: TestFonts::standard(),
        };
        let mut client = Client::new(host, Rng::from_seed(1));
        assert_eq!(client.reload(), [""; 0]);
        client
    }

    /// 100 by 100 units, at two pixels each.
    pub fn surface() -> Surface {
        Surface::new("window", Size::of(200, 200), 2.0)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::config::FontRenderMode;
    use super::fixture::{client, surface};
    use super::shader::UniformValue;
    use super::window::WindowEvent;
    use super::*;
    use crate::gui::ui::elements::Bindable;
    use crate::gui::ui::elements::controls::Button;
    use crate::gui::ui::elements::fixture::of;
    use crate::gui::ui::rendering::batch::Step;
    use crate::gui::ui::rendering::fixture::{boxes, outline};
    use crate::gui::ui::widget::{EventKind, Widget};
    use glam::Vec2;

    const XML: &str = r#"<ui>
        <stylesheet location="test:lss/own.lss"/>
        <root style="width: 100%; height: 100%">
            <label id="title" style="text-color: #ffffff00; text-shadow: false">ab</label>
        </root>
    </ui>"#;

    fn screen(client: &Client, now: Instant) -> ClientFrame {
        client
            .draw_screen(surface(), FrameInput::default(), now, true)
            .1
    }

    #[test]
    fn a_frame_is_built_from_a_file_to_a_draw_list() {
        let mut client = client();
        let now = Instant::now();
        let ui = client.load_ui(XML).unwrap();
        let ui = client.open_screen(ui, now);
        client.tick(now);
        let frame = screen(&client, now);
        assert_eq!(ui.screen(), Size::of(100, 100));
        assert_eq!(outline(&frame.list), ["fill", "glyphs"]);
        let batches: Vec<_> = frame.list.batches().collect();
        assert_eq!(boxes(&frame.list, batches[0]), [[0.0, 0.0, 30.0, 9.0]]);
        let page = "ldlib2:font/raster/18/0";
        let is_field = false;
        assert_eq!(
            batches[1].material,
            Material::Glyphs {
                page: page.to_owned(),
                is_field
            }
        );
        // Two letters six apart, eight units large, and yellow.
        let letters = boxes(&frame.list, batches[1]);
        assert_eq!(letters.len(), 2);
        assert_eq!((letters[1][0] - letters[0][0], letters[0][2]), (6.0, 8.0));
        let vertex = &frame.list.vertices(batches[1].material.format())[4 * 9..5 * 9];
        assert_eq!(vertex[5..], [1.0, 1.0, 0.0, 1.0]);
        // The images have to be made first.
        let names: Vec<_> = frame
            .uploads
            .iter()
            .map(|upload| upload.page.name())
            .collect();
        assert_eq!(names, [page; 3]);
        assert_eq!(screen(&client, now).uploads, []);

        assert!(client.close_screen() && !client.close_screen());
        assert_eq!(screen(&client, now), ClientFrame::default());
        assert!(client.load_ui("<ui>").is_none());
    }

    /// An element of a mod's.
    struct Lamp;

    impl Widget for Lamp {
        fn element_name(&self) -> &str {
            "lamp"
        }
    }

    #[test]
    fn a_mod_adds_an_element_and_how_it_is_drawn() {
        let mut client = client();
        assert!(client.elements.borrow_mut().register(|| Lamp));
        assert!(!client.elements.borrow_mut().register(|| Lamp));
        client.painter.add(|_: &Lamp, to| {
            to.fill(&Texture::fill(0xffff_ff00_u32 as i32));
        });
        let xml = r#"<ui><root><lamp style="width: 8; height: 4"/></root></ui>"#;
        let ui = client.load_ui(xml).unwrap();
        client.open_screen(ui, Instant::now());
        let frame = screen(&client, Instant::now());
        let batch = frame.list.batches().next().unwrap();
        assert_eq!(boxes(&frame.list, batch), [[46.0, 48.0, 8.0, 4.0]]);
    }

    #[test]
    fn a_layer_of_the_hud_is_drawn_and_ticked_without_a_screen() {
        let mut client = client();
        let now = Instant::now();
        let ui = client.load_ui(XML).unwrap();
        let hud = client.run(ui, now);
        let own = hud.clone();
        client.huds.add("test:hud", move || Some(own.clone()));
        client.tick(now);
        client.tick(now);
        assert_eq!(hud.ticks(), 2);
        let frame = client.draw_huds(surface(), FrameInput::default(), now);
        assert_eq!(outline(&frame.list), ["fill", "glyphs"]);
        assert_eq!(client.game.screen(), Size::of(100, 100));
    }

    #[test]
    fn a_window_has_a_frame_of_its_own() {
        let mut client = client();
        let now = Instant::now();
        let button = client.kit.element(Button::new(&client.kit));
        button.layout().width(20.0).height(10.0);
        let clicks = Rc::new(Cell::new(0));
        let heard = Rc::clone(&clicks);
        button.on(EventKind::Click, move |_| heard.set(heard.get() + 1));
        let ui = client.run(UI::new(button, Vec::new()), now);
        let id = client.windows.open(ui, Size::of(40, 20), Size::of(80, 40));
        let end = |client: &Client| {
            let input = FrameInput::default();
            client.end_frame(&surface(), input, now, true, false).1
        };
        let first = end(&client);
        assert_eq!(first.windows.len(), 1);
        assert_eq!((first.windows[0].0, first.captures.len()), (id, 0));
        assert!(!first.windows[0].1.list.steps.is_empty());
        client
            .windows
            .post(id, WindowEvent::PointerMoved(Vec2::new(20.0, 10.0)));
        for is_down in [true, false] {
            let modifiers = window::modifiers(0);
            let button = 0;
            let at = Vec2::new(20.0, 10.0);
            client.windows.post(
                id,
                WindowEvent::Button {
                    at,
                    button,
                    is_down,
                    modifiers,
                },
            );
        }
        end(&client);
        assert_eq!(clicks.get(), 1);
        client.close();
        assert_eq!(end(&client).windows, []);
    }

    #[test]
    fn a_scene_has_the_same_image_in_every_frame() {
        use crate::gui::ui::elements::scene::Scene;
        let mut client = client();
        let now = Instant::now();
        let scene = client.kit.element(Scene::new(&client.kit));
        scene.layout().width(40.0).height(20.0);
        client.open_screen(UI::new(scene, Vec::new()), now);
        // Without a HUD, as in the menu the game starts with.
        for _ in 0..3 {
            let scenes = screen(&client, now).scenes;
            let names: Vec<_> = scenes.iter().map(|pass| &*pass.target).collect();
            assert_eq!(names, ["ldlib2:scene/0"]);
            client.end_frame(&surface(), FrameInput::default(), now, false, true);
        }
    }

    #[test]
    fn a_setting_counts_from_the_next_tick() {
        let mut client = client();
        let now = Instant::now();
        let ui = client.load_ui(XML).unwrap();
        client.open_screen(ui, now);
        client.tick(now);
        screen(&client, now);
        let mut font = client.config.font();
        font.font_render_mode = FontRenderMode::Vanilla;
        client.config.set_font(&font);
        assert_eq!(outline(&screen(&client, now).list), ["fill", "glyphs"]);
        client.tick(now);
        let frame = screen(&client, now);
        assert_eq!(outline(&frame.list), ["fill", "text ab"]);
        assert_eq!(frame.dropped.len(), 1);
    }

    #[test]
    fn the_picture_of_the_game_is_taken_before_the_screen() {
        let client = client();
        let now = Instant::now();
        client.game.request();
        let input = FrameInput::default();
        let (copy, _) = client.draw_screen(surface(), input, now, false);
        assert_eq!(copy, None, "there is no world");
        let (copy, _) = client.draw_screen(surface(), input, now, true);
        assert_eq!(copy, Some(CaptureStep::Copy(Size::of(200, 200))));
        let (_, end) = client.end_frame(&surface(), input, now, true, true);
        assert_eq!(end.captures, []);
    }

    #[test]
    fn the_readout_is_about_the_frame_and_not_about_itself() {
        let mut client = client();
        let now = Instant::now();
        let ui = client.load_ui(XML).unwrap();
        client.open_screen(ui, now);
        assert!(client.toggle_font_overlay());
        for _ in 0..2 {
            screen(&client, now);
            let input = FrameInput::default();
            let (overlay, _) = client.end_frame(&surface(), input, now, true, true);
            assert!(
                overlay
                    .list
                    .steps
                    .iter()
                    .any(|step| matches!(step, Step::Draw(_)))
            );
        }
        screen(&client, now);
        assert_eq!(client.fonts.borrow_mut().take_stats().draws, 1);
        assert!(!client.toggle_font_overlay());
    }

    #[test]
    fn files_are_read_again_and_what_was_set_stays() {
        let mut client = client();
        let holder = client.shader("test:flat").unwrap();
        let fast = UniformValue::Floats(vec![3.0]);
        assert!(holder.set_uniform("Speed", fast.clone()));
        assert!(client.shader("test:gone").is_err());
        let ui = client.load_ui(XML).unwrap();
        let ui = client.open_screen(ui, Instant::now());
        screen(&client, Instant::now());
        assert!(!ui.styles().requires_calculation());
        client.reload();
        assert_eq!(
            client.shader("test:flat").unwrap().uniform("Speed"),
            Some(fast)
        );
        assert!(
            ui.styles().requires_calculation(),
            "its sheets may be others"
        );
        assert_eq!(client.text_width("aI", &TextStyle::default()), 8.0);
        client.tick(Instant::now() + Duration::from_secs(1));
    }

    #[test]
    fn a_value_shown_on_a_screen_can_be_changed_between_two_frames() {
        use crate::gui::ui::elements::text::{Text, TextElement};
        let mut client = client();
        let now = Instant::now();
        let ui = client.load_ui(XML).unwrap();
        let ui = client.open_screen(ui, now);
        screen(&client, now);
        let title = ui.find("title").unwrap();
        of::<TextElement>(&title).set_value(Text::literal("I"), false);
        let frame = screen(&client, now);
        let batch = frame.list.batches().nth(1).unwrap();
        assert_eq!(boxes(&frame.list, batch).len(), 1);
    }
}
