//! LDLib2 for Horizon: the library wired into the game.
//!
//! Everything the library *is* lives in the [`ldlib2`] crate, which has no game dependency and is
//! tested with `cargo test`. This crate is only the seam: the [`Hooks`] implementation that puts the
//! library's screens, HUD layers and input into the game, and the host adapters that give it a
//! clock, a font and a draw context.
//!
//! | File | |
//! |---|---|
//! | here | which event of the game is which call: the table of [`ldlib2::client`] |
//! | [`seam`] | the [`Client`](ldlib2::client::Client), and those calls |
//! | [`keys`] | a key vanilla named, as the GLFW number the library takes |
//! | [`host`] | what the library asks of the game |
//! | [`files`] | the library's files, from the game's `config/ldlib2/` |
//! | [`draw`] | a frame of the library's, with what the game lets a mod draw |
//! | [`panel`] | a UI to see it by |
//! | [`editor`] | the UI editor, as `/ldlib2_editor` |
//!
//! `python tools/e2e.py` puts it into a game and drives that.
//!
//! # What is not wired
//!
//! - Menus: `LDMenuTypes::read` and `Client::open_menu`. No menu of the library's is registered with the game.
//! - `BlockRenderers::at`. No block is.
//! - What an editor remembers. It runs — `/ldlib2_editor` opens it with a project in it — and its layout, its
//!   projects and its `EditorSettings` are read and written through [`files`], so they last. What they cannot
//!   do here is browse: [`EditorOptions::browser`] defaults to nothing, and a browser lists folders.

pub mod draw;
pub mod editor;
pub mod files;
pub mod host;
pub mod keys;
pub mod panel;
pub mod seam;

use glam::Vec2;
use mod_api::*;

use seam::{LAYER, MOD_ID};

struct Mod;

impl Default for Mod {
    fn default() -> Self {
        Self
    }
}

/// Whether the screen the game has open is the library's.
fn is_ours(host: &dyn ClientHost) -> bool {
    host.mod_screen() == Some(MOD_ID)
}

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn register(&self, _: &mut dyn Registrar, _: &RegistrationContext) {}

    /// The game starts: `Client::new` and the first `Client::reload`.
    fn client_setup(&self, host: &mut dyn ClientHost, _: &mut ClientSetupEvent) {
        seam::start(host);
    }

    /// Resource packs were loaded: `Client::reload`, in the next tick.
    fn client_resources_reloaded(
        &self,
        _: &mut dyn ClientHost,
        _: &mut ClientResourcesReloadedEvent,
    ) {
        seam::with(|seam| seam.reload());
    }

    /// Every tick: `Client::tick`, and the game's screen is opened or the library's closed.
    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        seam::with(|seam| seam.tick(host));
    }

    /// One layer of the game's, for all of the library's.
    fn register_gui_layers(&self, _: &RegistrationContext, event: &mut RegisterGuiLayersEvent<'_>) {
        event.layers.push(GuiLayer {
            id: LAYER.to_owned(),
            placement: GuiLayerPlacement::AboveAll,
        });
    }

    /// The HUD is drawn: `Client::draw_huds`.
    fn gui_layer_draw(&self, host: &dyn ClientHost, event: &mut GuiLayerDrawEvent<'_>) {
        if event.layer == LAYER {
            seam::with(|seam| seam.draw_huds(host, event.draw));
        }
    }

    /// A screen is drawn: `Client::draw_screen`.
    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if is_ours(host) {
            seam::with(|seam| seam.draw_screen(host, event.screen, event.draw));
        }
    }

    /// The frame is over: `Client::end_frame`.
    fn gui_render_post(&self, host: &dyn ClientHost, event: &mut GuiRenderPostEvent<'_>) {
        seam::with(|seam| seam.end_frame(host, event.batch));
    }

    /// The commands the chat completes.
    fn register_client_commands(
        &self,
        _: &mut dyn ClientHost,
        event: &mut RegisterClientCommandsEvent<'_>,
    ) {
        let usages = seam::with(|seam| seam.usages()).unwrap_or_default();
        event
            .commands
            .extend(usages.iter().map(|usage| Command::new(usage)));
    }

    /// A command is typed: `Commands::run`.
    fn command(&self, host: &mut dyn ClientHost, event: &mut CommandEvent<'_>) -> Flow {
        let has_run = seam::with(|seam| seam.command(host, event.command));
        event.cancelled |= has_run == Some(true);
        Flow::Continue
    }

    /// `ModularUI::mouse_pressed`.
    fn screen_mouse_button_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        if is_ours(host) {
            let (button, mods) = (event.button, event.modifiers);
            let is_heard = seam::with(|seam| seam.button(host, event.screen, button, mods, true));
            event.cancelled |= is_heard == Some(true);
        }
        Flow::Continue
    }

    /// `ModularUI::mouse_released`.
    fn screen_mouse_button_released_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonReleasedPreEvent<'_>,
    ) -> Flow {
        if is_ours(host) {
            let (button, mods) = (event.button, event.modifiers);
            let is_heard = seam::with(|seam| seam.button(host, event.screen, button, mods, false));
            event.cancelled |= is_heard == Some(true);
        }
        Flow::Continue
    }

    /// `ModularUI::mouse_moved`, for a drag that begins and ends between two frames. Any other move is seen when
    /// the screen is drawn.
    fn screen_mouse_dragged_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseDraggedPreEvent<'_>,
    ) -> Flow {
        if is_ours(host) {
            seam::with(|seam| seam.moved(event.screen));
        }
        Flow::Continue
    }

    /// `ModularUI::mouse_scrolled`.
    fn screen_mouse_scrolled_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseScrolledPreEvent<'_>,
    ) -> Flow {
        if is_ours(host) {
            let is_heard = seam::with(|seam| seam.scrolled(event.screen, event.scroll));
            event.cancelled |= is_heard == Some(true);
        }
        Flow::Continue
    }

    /// `ModularUI::key_pressed`. Cancelling stops the game's own use of the key — no Escape-close, no
    /// hotbar — but not its characters, which come by [`Hooks::screen_char_typed_pre`] either way.
    fn screen_key_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenKeyPressedPreEvent<'_>,
    ) -> Flow {
        if is_ours(host) {
            let (at, key, mods) = (Vec2::from_array(event.screen.mouse), event.key, event.modifiers);
            let is_heard = seam::with(|seam| seam.key_pressed(at, key, mods));
            event.cancelled |= is_heard == Some(true);
        }
        Flow::Continue
    }

    /// `ModularUI::key_released`. A press that was cancelled still releases here, as vanilla's does.
    fn screen_key_released_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenKeyReleasedPreEvent<'_>,
    ) -> Flow {
        if is_ours(host) {
            let (at, key, mods) = (Vec2::from_array(event.screen.mouse), event.key, event.modifiers);
            let is_heard = seam::with(|seam| seam.key_released(at, key, mods));
            event.cancelled |= is_heard == Some(true);
        }
        Flow::Continue
    }

    /// `ModularUI::char_typed` — what the layout made of the keys. This is how a text field gets its
    /// text: the field takes the character, and the game's own typing is cancelled with it.
    fn screen_char_typed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenCharTypedPreEvent<'_>,
    ) -> Flow {
        if is_ours(host) {
            let (at, c) = (Vec2::from_array(event.screen.mouse), event.c);
            let is_heard = seam::with(|seam| seam.char_typed(at, c));
            event.cancelled |= is_heard == Some(true);
        }
        Flow::Continue
    }

    /// The game ends: `Client::close`.
    fn game_shutting_down(&self, _: HostSide<'_>, _: &mut GameShuttingDownEvent) {
        seam::with(|seam| seam.close());
    }
}
