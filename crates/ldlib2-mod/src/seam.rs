//! `ClientProxy` and `ClientEventListener` — the library's [`Client`], and what the game's events do to it.
//!
//! There is one for the client, in a thread's own storage: the library is made of [`Rc`](std::rc::Rc)s, a mod has
//! to be `Sync`, and all of the client's hooks are on one thread. On any other thread there is none, and
//! [`with`] does nothing.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use glam::Vec2;
use ldlib2::client::config::FontRenderMode;
use ldlib2::client::window::modifiers;
use ldlib2::client::{Client, ClientFrame};
use ldlib2::gui::ui::rendering::FrameInput;
use ldlib2::gui::ui::widget::ModularUI;
use ldlib2::utils::Rng;
use mod_api::{ClientHost, DrawContext, ScreenView, Text};

use crate::draw;
use crate::host::GameHost;
use crate::{editor, keys, panel};
use crate::panel::{Place, Values};

/// The id of the mod, which its screen has too.
pub const MOD_ID: &str = "ldlib2";
/// The layer of the HUD that the library's are in.
pub const LAYER: &str = "ldlib2:huds";

/// How many ticks a screen waits for the game to close another, such as the chat the command was typed in. After
/// that it is forgotten, and does not come up when nobody expects it any more.
const PATIENCE: u32 = 20;

/// The client, and how far the game is with it.
pub struct Seam {
    client: Client,
    host: GameHost,
    /// Whether the game has our screen open, and not only the library.
    is_open: bool,
    /// The same, for the panel of the HUD to make room for it.
    has_screen: Rc<Cell<bool>>,
    /// How often in a row the game did not open our screen.
    refusals: u32,
    /// Whether resources were loaded since they were last read.
    is_stale: bool,
    /// What was said to be missing already.
    missing: BTreeSet<&'static str>,
}

thread_local! {
    static SEAM: RefCell<Option<Seam>> = const { RefCell::new(None) };
}

/// Does something with the client. `None` before [`start`], and on a thread that has no client.
pub fn with<T>(act: impl FnOnce(&mut Seam) -> T) -> Option<T> {
    SEAM.with(|seam| seam.try_borrow_mut().ok()?.as_mut().map(act))
}

/// Makes the client, with the panel in it. For `client_setup`, when there are resources.
pub fn start(game: &dyn ClientHost) {
    // Nothing can have an id before this.
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen::host::stir(game.millis());
    let host = GameHost::default();
    host.follow(game);
    host.read(game);
    host.read_sheets(game);
    let seam = Seam::new(host, game.millis());
    SEAM.with(|own| own.replace(Some(seam)));
}

fn add_panel(client: &mut Client, has_screen: Rc<Cell<bool>>, now: Instant) {
    let values = Values::default();
    let Some(ui) = panel::make(client, &values, Place::Corner) else {
        log::error!("the panel could not be made");
        return;
    };
    let hud = client.run(ui, now);
    let is_shown = move || (!has_screen.get()).then(|| hud.clone());
    client.huds.add("ldlib2:panel", is_shown);
    client.add_screen_test(panel::NAME, move |client| {
        let ui = panel::make(client, &values, Place::Middle);
        let ui = ui.expect("the one of the HUD was made of the same");
        // A screen test is only an element, and so its stylesheets have to be.
        for sheet in ui.stylesheets {
            ui.root.add_local_stylesheet(sheet);
        }
        ui.root
    });
}

impl Seam {
    /// `new ClientProxy`, over a host that has read what there is.
    fn new(host: GameHost, seed: u64) -> Self {
        let now = ldlib2::client::ClientHost::now(&host);
        let mut client = Client::new(host.clone(), Rng::from_seed(seed));
        // Letters from an atlas would take a decoder for fonts, and the game has one.
        let mut font = client.config.font();
        font.font_render_mode = FontRenderMode::Vanilla;
        client.config.set_font(&font);
        client.reload();
        // The setting counts from the next tick, and a frame may come before that.
        client.tick(now);
        let has_screen = Rc::new(Cell::new(false));
        add_panel(&mut client, Rc::clone(&has_screen), now);
        editor::install(&mut client);
        Self {
            client,
            host,
            is_open: false,
            refusals: 0,
            is_stale: false,
            has_screen,
            missing: BTreeSet::new(),
        }
    }

    /// `RegisterClientReloadListenersEvent` — has the next tick read the resources again. They cannot be read yet:
    /// see [`GameHost::read`].
    pub fn reload(&mut self) {
        self.is_stale = true;
    }

    /// `RegisterClientCommandsEvent` — each command with each word that can follow it.
    ///
    /// A command that takes nothing has no word to follow it with, and the game is told of it by its name
    /// alone. Without that branch `/ldlib2_editor` would exist and the chat would never complete it.
    pub fn usages(&self) -> Vec<String> {
        let commands = &self.client.commands;
        let usages = |name: String| {
            let mut words = commands.suggest(&self.client, &format!("{name} "));
            if words.is_empty() {
                words.push(String::new());
            }
            words
                .into_iter()
                .map(move |word| format!("{name} {word}").trim_end().to_owned())
        };
        commands.names().into_iter().flat_map(usages).collect()
    }

    /// Runs a line that was typed, if it is a command of the library's. False when it is not.
    pub fn command(&mut self, game: &mut dyn ClientHost, line: &str) -> bool {
        let first = line.split_whitespace().next().unwrap_or_default();
        if !self
            .client
            .commands
            .names()
            .iter()
            .any(|name| name == first)
        {
            return false;
        }
        self.host.follow(game);
        let commands = self.client.commands.clone();
        let answer = match commands.run(&mut self.client, line) {
            Ok(answer) => answer,
            Err(error) => format!("§c{error}"),
        };
        if !answer.is_empty() && game.chat_line(Text::literal(answer)).is_err() {
            log::warn!("the answer to /{line} is too long for the chat");
        }
        true
    }

    /// `ClientTickEvent.Post` — and `setScreen` with it: the game opens ours once the chat is closed, and the
    /// library's ends when the game's did.
    pub fn tick(&mut self, game: &mut dyn ClientHost) {
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen::host::stir(game.millis());
        // `config_files` is `WorldOnly`, so the library's files can only be handed over from here.
        self.host.files(game);
        let now = self.host.follow(game);
        if std::mem::take(&mut self.is_stale) {
            self.host.read(game);
            // A pack that moved a sprite moved every region with it, so the atlas is read again.
            self.host.read_sheets(game);
            self.client.reload();
        }
        let is_ours = game.mod_screen() == Some(MOD_ID);
        if self.is_open && !is_ours {
            self.is_open = false;
            self.client.close_screen();
        } else if self.client.screen().is_some() && !self.is_open {
            self.is_open = is_ours || game.mod_screen_open(MOD_ID);
            self.refusals = if self.is_open { 0 } else { self.refusals + 1 };
            if self.refusals > PATIENCE {
                self.refusals = 0;
                self.client.close_screen();
            }
        }
        self.has_screen.set(self.is_open);
        self.client.tick(now);
    }

    fn input(&self, mouse: [f32; 2], partial_tick: f32, game: &dyn ClientHost) -> FrameInput {
        FrameInput {
            mouse: Vec2::from_array(mouse),
            partial_tick,
            time: Duration::from_millis(game.millis()),
            ..FrameInput::default()
        }
    }

    /// `RegisterGuiLayersEvent` — the layers of the library, in the one layer of the game that is ours.
    pub fn draw_huds(&mut self, game: &dyn ClientHost, to: &mut dyn DrawContext) {
        let now = self.host.follow(game);
        let input = self.input([0.0; 2], 0.0, game);
        let frame = self.client.draw_huds(self.host.window(), input, now);
        self.draw(&frame, to);
    }

    /// `ScreenEvent.Render`.
    pub fn draw_screen(
        &mut self,
        game: &dyn ClientHost,
        view: &ScreenView<'_>,
        to: &mut dyn DrawContext,
    ) {
        let now = self.host.follow(game);
        self.moved(view);
        let input = self.input(view.mouse, view.partial_tick, game);
        let (copy, frame) = self
            .client
            .draw_screen(self.host.window(), input, now, true);
        if copy.is_some() {
            self.miss(["picture of the game"]);
        }
        self.draw(&frame, to);
    }

    /// `RenderFrameEvent.Post`.
    pub fn end_frame(&mut self, game: &dyn ClientHost, to: &mut dyn DrawContext) {
        let now = self.host.follow(game);
        let input = self.input([0.0; 2], 0.0, game);
        let surface = self.host.window();
        let (overlay, end) = self
            .client
            .end_frame(&surface, input, now, true, self.is_open);
        if !end.captures.is_empty() {
            self.miss(["picture of the game"]);
        }
        if !end.windows.is_empty() {
            self.miss(["window of the system"]);
        }
        self.draw(&overlay, to);
    }

    fn draw(&mut self, frame: &ClientFrame, to: &mut dyn DrawContext) {
        let missing = draw::frame(frame, &self.host, self.host.window().gui_scale, to);
        self.miss(missing);
    }

    /// Says once what is asked for and cannot be drawn.
    fn miss(&mut self, names: impl IntoIterator<Item = &'static str>) {
        for name in names {
            if self.missing.insert(name) {
                log::warn!("a UI asks for what this mod cannot draw: {name}");
            }
        }
    }

    /// The screen, if the game shows it.
    fn screen(&self) -> Option<&ModularUI> {
        self.client.screen().filter(|_| self.is_open)
    }

    /// Says the game is showing our screen, which [`Seam::tick`] works out from the game and a test has no
    /// game to work it out from.
    #[cfg(test)]
    fn show_screen(&mut self) {
        self.is_open = true;
    }

    /// `Screen.mouseMoved` and `mouseDragged`.
    pub fn moved(&self, view: &ScreenView<'_>) {
        self.moved_to(Vec2::from_array(view.mouse));
    }

    /// The same, for a key: the screen hooks hand over a whole [`ScreenView`] and a key has no use for
    /// most of it, so the pointer is all that is taken.
    fn moved_to(&self, at: Vec2) {
        if let Some(screen) = self.screen().filter(|screen| screen.pointer() != at) {
            screen.mouse_moved(at);
        }
    }

    /// `Screen.mouseClicked` and `mouseReleased`. False when the screen is not ours.
    pub fn button(
        &self,
        game: &dyn ClientHost,
        view: &ScreenView<'_>,
        button: i32,
        mods: u32,
        is_down: bool,
    ) -> bool {
        self.moved(view);
        let now = self.host.follow(game);
        let Some(screen) = self.screen() else {
            return false;
        };
        let at = Vec2::from_array(view.mouse);
        screen.set_modifiers(modifiers(mods as i32));
        if is_down {
            screen.mouse_pressed(at, button);
        } else {
            screen.mouse_released(at, button, now);
        }
        true
    }

    /// `Screen.mouseScrolled`. False when the screen is not ours.
    pub fn scrolled(&self, view: &ScreenView<'_>, by: [f64; 2]) -> bool {
        self.moved(view);
        let by = Vec2::new(by[0] as f32, by[1] as f32);
        let screen = self.screen();
        screen
            .map(|screen| screen.mouse_scrolled(Vec2::from_array(view.mouse), by))
            .is_some()
    }

    /// `Screen.keyPressed`, over a key vanilla named and a pointer where it is. False when the screen is
    /// not ours, or when the name is one GLFW does not number — see [`keys`].
    ///
    /// The scan code is [`keys::UNKNOWN`]: the screen hooks do not carry one, and nothing in the library
    /// reads it. A chord that is a command, ctrl+C for instance, runs here rather than in the game.
    pub fn key_pressed(&self, at: Vec2, key: &str, mods: u32) -> bool {
        self.moved_to(at);
        let mods = modifiers(mods as i32);
        self.screen()
            .is_some_and(|screen| screen.key_pressed(keys::code_of(key), keys::UNKNOWN, mods))
    }

    /// `Screen.keyReleased`. A press the game cancelled still releases, as vanilla's does.
    ///
    /// False in practice: no element of the library listens for `KeyUp`, and Java's do not either. It is
    /// wired because a mod's own element may listen, and because vanilla releases a cancelled press.
    pub fn key_released(&self, at: Vec2, key: &str, mods: u32) -> bool {
        self.moved_to(at);
        let mods = modifiers(mods as i32);
        self.screen()
            .is_some_and(|screen| screen.key_released(keys::code_of(key), keys::UNKNOWN, mods))
    }

    /// `Screen.charTyped` — what the keyboard layout made of the keys, which is not the same as the keys.
    /// AZERTY's key at QWERTY's W types a `z`, and a dead key's accent arrives as its character.
    pub fn char_typed(&self, at: Vec2, c: char) -> bool {
        self.moved_to(at);
        self.screen().is_some_and(|screen| screen.char_typed(c))
    }

    /// `GameShuttingDownEvent`.
    pub fn close(&mut self) {
        self.client.close();
    }
}

#[cfg(test)]
mod tests {
    use mod_api::{GuiClipRefusal, GuiVertex};

    use super::*;

    /// Writes down the texts and the sprites, and counts the triangles.
    #[derive(Default)]
    struct Drawn {
        texts: Vec<String>,
        sprites: Vec<(String, [f32; 4], [f32; 4])>,
        triangles: usize,
    }

    impl DrawContext for Drawn {
        fn triangles(&mut self, triangles: &[[GuiVertex; 3]]) {
            self.triangles += triangles.len();
        }

        fn sprite(&mut self, name: &str, src: [f32; 4], dst: [f32; 4], _: Option<u32>) -> bool {
            self.sprites.push((name.to_owned(), src, dst));
            true
        }

        fn text_scaled(&mut self, text: &str, _: [f32; 2], _: u32, _: bool, scale: f32) {
            assert_eq!(scale, 1.0);
            self.texts.push(text.to_owned());
        }

        fn push_clip(&mut self, _: [f32; 4]) -> Result<(), GuiClipRefusal> {
            Ok(())
        }

        fn pop_clip(&mut self) -> Result<(), GuiClipRefusal> {
            Ok(())
        }
    }

    /// The images [`dusk`](../assets/ldlib2/lss/dusk.lss) names, as the game's GUI atlas would answer
    /// them. A test has no game to read the atlas, so [`GameHost::read_sheets`] has nothing to fill the
    /// cache with.
    fn seam() -> Seam {
        let theme = include_str!("../assets/ldlib2/lss/dusk.lss");
        let host = GameHost::fixture("ldlib2:lss/dusk.lss", theme)
            .with_sheet("ldlib2:textures/gui/down.png", "ldlib2:gui/down", [16, 16])
            .with_sheet("ldlib2:textures/gui/right.png", "ldlib2:gui/right", [16, 16])
            .with_sheet(
                "ldlib2:textures/gui/icon/gdp_icons.png",
                "ldlib2:gui/icon/gdp_icons",
                [256, 256],
            );
        Seam::new(host, 1)
    }

    /// Draws the HUD or the screen, for which nothing may be missing.
    #[track_caller]
    fn drawn(seam: &mut Seam, is_hud: bool) -> Drawn {
        let now = Instant::now();
        let (window, input) = (seam.host.window(), FrameInput::default());
        let frame = if is_hud {
            seam.client.draw_huds(window, input, now)
        } else {
            seam.client.draw_screen(window, input, now, true).1
        };
        let mut drawn = Drawn::default();
        seam.draw(&frame, &mut drawn);
        assert_eq!(seam.missing, BTreeSet::new());
        assert!(drawn.triangles > 100, "the theme was not found");
        drawn
    }

    #[test]
    fn what_is_done_on_the_screen_is_seen_on_the_hud() {
        let mut seam = seam();
        assert_eq!(
            drawn(&mut seam, true).texts,
            [
                "LDLib2 in Rust",
                "Volume: 0",
                "Press me",
                "Pressed 0 times",
                "Typed: ",
                // The field's placeholder, which the theme gives it.
                "text_field.empty"
            ]
        );
        let line = "ldlib2_screen_test panel";
        assert_eq!(
            seam.usages(),
            [
                "ldlib2_client reload_shader",
                "ldlib2_screen_test editor",
                line,
                // Last, because `editor::install` adds it after the library's own.
                "ldlib2_editor"
            ]
        );
        let commands = seam.client.commands.clone();
        assert_eq!(commands.run(&mut seam.client, line), Ok(String::new()));
        drawn(&mut seam, false);
        let screen = seam.client.screen().cloned().unwrap();
        let find = |id| screen.find(id).unwrap();
        let (slider, button) = (find("slider"), find("button"));
        let along = slider.position() + slider.size() * Vec2::new(0.75, 0.5);
        for at in [along, button.position() + button.size() / 2.0] {
            screen.mouse_moved(at);
            screen.mouse_pressed(at, 0);
            screen.mouse_released(at, 0, Instant::now());
        }
        // The keyboard, by the names the game gives them rather than the numbers the library takes.
        seam.show_screen();
        find("field").focus();
        let at = Vec2::ZERO;
        for c in "hello".chars() {
            assert!(seam.char_typed(at, c), "{c} was not heard");
        }
        // A key a field answers to rather than one it types: backspace takes a character off.
        assert!(seam.key_pressed(at, "key.keyboard.backspace", 0), "backspace was not heard");
        // The release reaches the screen and nobody takes it. No element of the library listens for
        // KeyUp — Java's do not either — so a release never cancels the game's own use of a key.
        assert!(!seam.key_released(at, "key.keyboard.backspace", 0));
        // A name GLFW does not number still reaches the focused element, which ignores it. Had it been
        // read as a space the text asserted below would carry one.
        seam.key_pressed(at, "key.keyboard.media.play", 0);
        seam.client.tick(Instant::now());
        let said = drawn(&mut seam, true).texts;
        assert_eq!(said[3], "Pressed 1 times");
        assert_eq!(said[4], "Typed: hell");
        let volume: f32 = said[1].trim_start_matches("Volume: ").parse().unwrap();
        assert!((volume - 75.0).abs() < 5.0, "{volume}");
    }

    /// A sprite reaches the game as a sprite: by the name the GUI atlas packed it under, with the part
    /// of the image the element asked for and the box it goes in. The panel above has no sprite, so this
    /// is the only thing here that proves [`draw`] draws one.
    #[test]
    fn a_sprite_is_drawn_by_the_name_the_atlas_packed_it_under() {
        use ldlib2::utils::Rng;

        let theme = include_str!("../assets/ldlib2/lss/dusk.lss");
        let host = GameHost::fixture("ldlib2:lss/dusk.lss", theme)
            .with_sheet("ldlib2:textures/gui/down.png", "ldlib2:gui/down", [16, 16]);
        let mut client = Client::new(host.clone(), Rng::from_seed(1));
        client.reload();
        let xml = r#"<ui>
            <stylesheet location="ldlib2:lss/dusk.lss"/>
            <root style="width: 100%; height: 100%">
                <element style="width: 20; height: 15; background: sprite(ldlib2:textures/gui/down.png)"/>
            </root>
        </ui>"#;
        let ui = client.load_ui(xml).expect("the document was read");
        let ui = client.run(ui, Instant::now());
        client.huds.add("sprite", move || Some(ui.clone()));

        let frame = client.draw_huds(host.window(), FrameInput::default(), Instant::now());
        let mut drawn = Drawn::default();
        seam_draw(&host, &frame, &mut drawn);
        let [(name, src, dst)] = drawn.sprites.as_slice() else {
            panic!("expected one sprite, got {:?}", drawn.sprites);
        };
        assert_eq!(name, "ldlib2:gui/down");
        assert!(src[2] > 0.0 && src[3] > 0.0, "the part of the image: {src:?}");
        assert!(dst[2] > 0.0 && dst[3] > 0.0, "the box it goes in: {dst:?}");
    }

    /// [`Seam::draw`] without a seam: the frame is drawn with `host`'s sheets and nothing else.
    fn seam_draw(host: &GameHost, frame: &ClientFrame, to: &mut Drawn) {
        let missing = draw::frame(frame, host, host.window().gui_scale, to);
        assert_eq!(missing, BTreeSet::new(), "something could not be drawn");
    }
}
