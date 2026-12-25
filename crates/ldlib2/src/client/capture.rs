//! `GameFrameCapture` — a picture of the game, for a UI that shows it behind something. The editor does, for a
//! HUD.
//!
//! # A capture without a device
//!
//! Is a request, and a name. Whoever draws the picture draws an image called [`GAME_FRAME`] and thereby asks for
//! the next one, and [`CaptureStep`] tells the host when to copy the game's frame to that image, and when nobody
//! has asked for so long that it can let go of it. Neither the copy nor the image is here.
//!
//! The copy is made *before* the screen is drawn, so that a screen that shows it is not in its own picture. Only
//! one is made in a frame, and the first counts: a mod that draws a HUD of its own takes it before that with
//! [`GameFrame::capture`].
//!
//! The size of the screen is here as well, for the same UI wants to be as large.
//!
//! # `RenderTargetScope`
//!
//! Is gone. It puts back the framebuffer that was bound before a pass, for Java's targets are a state of the
//! device that any call can change. Here a [`DrawList`](crate::gui::ui::rendering::batch::DrawList) says what
//! each step draws on, [`pop_surface`](GuiContext::pop_surface) goes back to the surface that was interrupted,
//! and a [`ScenePass`](super::scene::ScenePass) has a target of its own.

use std::cell::Cell;

use glam::Vec2;

use crate::gui::ui::rendering::GuiContext;
use crate::gui::ui::rendering::batch::{Material, Mesh, Quad, VertexFormat};
use crate::math::Size;

/// What the image is called.
pub const GAME_FRAME: &str = "ldlib2:game_frame";
/// `IDLE_FRAMES` — how many frames nobody has to ask before the image goes. It is tens of megabytes.
const IDLE_FRAMES: u64 = 200;

/// What a host does about [`GAME_FRAME`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureStep {
    /// Copy what has been drawn of the game so far, so many pixels large. Its alpha has to be made one, for the
    /// world leaves it as it likes. It is drawn smaller, so it should be sampled smoothly.
    Copy(Size),
    /// Let go of it.
    Release,
}

/// `GameFrameCapture`, and the size of the game's screen.
#[derive(Debug, Default)]
pub struct GameFrame {
    /// The size of the screen, in units.
    screen: Cell<Size>,
    frame: Cell<u64>,
    requested_at: Cell<Option<u64>>,
    copied_at: Cell<Option<u64>>,
    /// How large the image is, while there is one.
    image: Cell<Option<Size>>,
}

impl GameFrame {
    /// `getGuiScaledWidth` and `getGuiScaledHeight`. A window that is minimized has no size, and this is the one
    /// it had.
    pub fn screen(&self) -> Size {
        self.screen.get()
    }

    /// The game's window has another size.
    pub fn set_screen(&self, size: Size) {
        if size.width > 0 && size.height > 0 {
            self.screen.set(size);
        }
    }

    /// `request` — keeps the picture coming. Call it whenever it is drawn.
    pub fn request(&self) {
        self.requested_at.set(Some(self.frame.get()));
    }

    /// How large the picture is, in pixels. `None` when there is none.
    pub fn image(&self) -> Option<Size> {
        self.image.get()
    }

    /// `isWanted` — whether somebody asked in this frame or the last, and it was not copied in this one.
    pub fn is_wanted(&self) -> bool {
        let frame = self.frame.get();
        let requested = self.requested_at.get();
        self.copied_at.get() != Some(frame) && requested.is_some_and(|at| frame - at <= 1)
    }

    /// `capture` — copies the game's frame now, if that is wanted. `framebuffer` is how large it is, and `None`
    /// when the player is in no world.
    pub fn capture(&self, framebuffer: Option<Size>) -> Option<CaptureStep> {
        let size = framebuffer.filter(|size| size.width > 0 && size.height > 0)?;
        self.is_wanted().then(|| {
            self.copied_at.set(Some(self.frame.get()));
            self.image.set(Some(size));
            CaptureStep::Copy(size)
        })
    }

    /// `onFrameRendered` — the frame is over. Without a screen, that is when it is copied.
    pub fn end_frame(&self, framebuffer: Option<Size>, has_screen: bool) -> Vec<CaptureStep> {
        let copy = if has_screen {
            None
        } else {
            self.capture(framebuffer)
        };
        let frame = self.frame.get() + 1;
        self.frame.set(frame);
        let requested = self.requested_at.get();
        let is_idle = requested.is_none_or(|at| frame - at > IDLE_FRAMES);
        let is_over = self.image.get().is_some() && (is_idle || framebuffer.is_none());
        let release = is_over.then(|| {
            self.image.set(None);
            CaptureStep::Release
        });
        copy.into_iter().chain(release).collect()
    }

    /// `draw` — the last picture on this box, or nothing when there is none yet, and asks for the next. False
    /// when nothing was drawn.
    pub fn draw(&self, context: &mut GuiContext<'_>, position: Vec2, size: Vec2) -> bool {
        self.request();
        if self.image.get().is_none() || !size.cmpgt(Vec2::ZERO).all() {
            return false;
        }
        let mut mesh = Mesh::new(VertexFormat::Plain);
        mesh.quad(Quad::new(position, size), &[1.0; 4]);
        context.draw_mesh(Material::Image(GAME_FRAME.to_owned()), mesh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::rendering::FrameInput;
    use crate::gui::ui::rendering::batch::DrawList;
    use crate::gui::ui::rendering::fixture::{TestHost, boxes, drawn, outline};

    const FULL: Size = Size::of(1920, 1080);

    fn draw(game: &GameFrame) -> DrawList {
        drawn(&TestHost::default(), FrameInput::default(), |context| {
            game.draw(context, Vec2::new(1.0, 2.0), Vec2::new(16.0, 9.0));
        })
    }

    #[test]
    fn nothing_is_copied_or_drawn_until_somebody_asks() {
        let game = GameFrame::default();
        assert_eq!(game.capture(Some(FULL)), None);
        assert_eq!(game.end_frame(Some(FULL), false), []);
        // Asking for the first is all that drawing it does.
        assert_eq!(draw(&game), DrawList::default());
        assert!(game.is_wanted());
        assert_eq!(game.end_frame(Some(FULL), true), []);

        assert_eq!(game.capture(Some(FULL)), Some(CaptureStep::Copy(FULL)));
        assert_eq!(
            game.capture(Some(FULL)),
            None,
            "the first of a frame counts"
        );
        let list = draw(&game);
        assert_eq!(outline(&list), [format!("image {GAME_FRAME}")]);
        let batch = list.batches().next().unwrap();
        assert_eq!(boxes(&list, batch), [[1.0, 2.0, 16.0, 9.0]]);
        assert_eq!(game.image(), Some(FULL));
    }

    #[test]
    fn without_a_screen_it_is_copied_at_the_end() {
        let game = GameFrame::default();
        game.request();
        assert_eq!(game.end_frame(Some(FULL), false), [CaptureStep::Copy(FULL)]);
        // It was asked for in the last frame, and that is enough for this one.
        assert_eq!(game.end_frame(Some(FULL), false), [CaptureStep::Copy(FULL)]);
        assert_eq!(game.end_frame(Some(FULL), false), []);
    }

    #[test]
    fn the_image_goes_when_nobody_asks_and_with_the_world() {
        let game = GameFrame::default();
        game.request();
        game.capture(Some(FULL));
        let steps: Vec<_> = (0..IDLE_FRAMES + 50)
            .filter(|_| !game.end_frame(Some(FULL), true).is_empty())
            .collect();
        assert_eq!(steps, [IDLE_FRAMES]);
        assert_eq!(game.image(), None);

        game.request();
        game.capture(Some(FULL));
        assert_eq!(game.end_frame(None, false), [CaptureStep::Release]);
        assert_eq!(game.end_frame(None, false), []);
        game.request();
        assert_eq!(game.capture(None), None);
        assert_eq!(game.capture(Some(Size::of(0, 0))), None, "minimized");
    }

    #[test]
    fn a_minimized_window_is_as_large_as_it_was() {
        let game = GameFrame::default();
        assert_eq!(game.screen(), Size::ZERO);
        game.set_screen(Size::of(320, 240));
        game.set_screen(Size::of(0, 0));
        assert_eq!(game.screen(), Size::of(320, 240));
    }
}
