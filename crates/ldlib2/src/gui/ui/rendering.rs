//! `gui.ui.rendering` — what a UI looks like, as a list of things to draw.
//!
//! [`GuiContext`] is where a frame is drawn: it keeps the pose, the scissor boxes, the tint and the
//! layers, and everything drawn with it ends up in a [`DrawList`]. [`GuiContext::draw_ui`] draws a
//! whole [`ModularUI`], whose own [`draw`](ModularUI::draw) decides what is visible and where.
//!
//! ```text
//! let mut context = GuiContext::new(&host, surface, input);
//! context.draw_ui(&ui, &mut |context, element, frame| { /* what is special to an element */ });
//! let list = context.finish();   // buffers and steps, for mod-ldlib2 to hand to the game
//! ```
//!
//! # Why this is two files and the textures are one
//!
//! [`batch`] knows vertices, pixels and nothing else: no element, no texture, no pose stack. This file
//! is the state in between, which knows all of them. The split is Java's `rendering.batch`, and it is
//! the only one in either package that something would have to cross. The textures of `gui.texture` are
//! one short function each over the same three helpers, so they stay in [one file](crate::gui::texture).
//!
//! # What each class became
//!
//! | Java | Rust |
//! |---|---|
//! | `GUIContext` | [`GuiContext`] |
//! | `EnhancedPoseStack` | [`PoseStack`], a stack of [`Mat4`]. Its callback kept the local mouse position up to date; [`GuiContext::local_mouse`] works it out when asked |
//! | `UISurface`, `MainWindowSurface` | [`Surface`]. The game window is the one the host passes this frame |
//! | `OffscreenSurface` | [`Surface`] as well, and [`GuiScale`] for the setting it has of its own |
//! | `SurfaceStack` | in the context: [`GuiContext::push_surface`]. A texture is handed the context, so nothing has to ask a global which surface it is on |
//! | `UIScissor` | [`Surface::scissor_box`] |
//! | `UIVisualLayer` | [`GuiContext::push_layer`] and [`GuiContext::pop_layer`]. Its pool is [`DrawBatcher::take_layer`] |
//! | `UIRenderProfiler` | [`RenderProfiler`] |
//! | `batch` | [`batch`] |
//!
//! # What was dropped, for only Minecraft's framebuffer needed it
//!
//! - `isMainWindow`, and with it the whole of `UIScissor` being a correction. `GuiGraphics` flips a
//!   scissor box against the game window, which is wrong on any other target. A box here is counted
//!   from the corner up left of its own surface; [`flip`] is for a device that counts from below.
//! - `target()`, `colorTextureId`, `destroy`: a surface has a name, and the host has the image. Drawn as
//!   [`Material::Image`] of that name, a surface is a picture like any other.
//! - `windowHandle`, `screenWidth` and `screenHeight`, which are for asking the system where the pointer
//!   is. Input comes in as positions in the UI: see [`ModularUI`].
//! - The size and reuse of targets across frames. [`DrawList::layers`] says what is needed.
//!
//! # Deviations
//!
//! - A scissor box is around all four corners of what was asked for. Java takes two, so under a rotation
//!   it cuts off too much, or everything. Its edges go out to whole pixels where Java's are cut short,
//!   which is the same for whole numbers of pixels to the unit.
//! - A `pop` with nothing left is `false`, and changes nothing.
//! - A mask is drawn once. Java draws it again each time a layer within is closed.
//! - The tint is multiplied into colours as they are recorded. An item stack is tinted once and not both
//!   by its colour and by the shader's.
//! - The dragged texture and the tooltips are the host's to draw, after [`GuiContext::draw_ui`]. The
//!   first is [`ModularUI::drag`] and one call of [`GuiContext::draw_texture`]; the second are the game's.

pub mod batch;

use std::collections::{BTreeMap, VecDeque};
use std::mem;
use std::time::Duration;

use glam::{Mat4, Vec2, Vec4};

use self::batch::{
    DrawBatcher, DrawList, FrameStats, HostContent, HostDraw, Material, Mesh, Quad, Target,
    VertexFormat,
};
use super::style::values::Texture;
use super::widget::{DrawFrame, DrawPhase, ModularUI, UIElement, outward, project};
use crate::gui::texture::{AtlasSprite, GuiTexture, Nesting};
use crate::math::{Position, Rect, Size};
use crate::utils::ColorUtils;
use crate::utils::xml::TextStyle;

/// White, which as a tint changes nothing.
const NO_TINT: i32 = -1;
/// How far a line of text may reach past its box, in GUI units: its shadow, and a slanted letter.
const TEXT_MARGIN: f32 = 2.0;

// ---- surfaces ----

/// `UISurface` — what a UI is drawn on.
#[derive(Clone, Debug, PartialEq)]
pub struct Surface {
    /// What [`Target::Surface`] calls it, and [`Material::Image`] when it is drawn as a picture.
    pub name: String,
    /// `framebufferWidth` and `framebufferHeight`, in pixels.
    pub framebuffer: Size,
    /// `guiScale` — how many pixels a GUI unit is.
    pub gui_scale: f32,
}

impl Surface {
    /// One of that size. It is at least a pixel, and a scale that is none is one.
    pub fn new(name: impl Into<String>, framebuffer: Size, gui_scale: f32) -> Self {
        let is_scale = gui_scale.is_finite() && gui_scale > 0.0;
        Self {
            name: name.into(),
            framebuffer: Size::of(framebuffer.width.max(1), framebuffer.height.max(1)),
            gui_scale: if is_scale { gui_scale } else { 1.0 },
        }
    }

    /// `guiScaledWidth` and `guiScaledHeight` — how large it is to a UI.
    pub fn gui_size(&self) -> Size {
        let units = |pixels: i32| (pixels as f32 / self.gui_scale).ceil() as i32;
        Size::of(
            units(self.framebuffer.width),
            units(self.framebuffer.height),
        )
    }

    /// `UIScissor.reapply` — a box in GUI units as pixels of this surface, and none outside of it. What
    /// is empty or reversed comes out as [`Rect::ZERO`].
    pub fn scissor_box(&self, rect: Rect) -> Rect {
        let scaled = |edge: i32| edge as f32 * self.gui_scale;
        let own = Rect::of(Position::ORIGIN, self.framebuffer);
        let pixels = own.intersects(Rect::of_absolute(
            scaled(rect.left).floor() as i32,
            scaled(rect.up).floor() as i32,
            scaled(rect.right).ceil() as i32,
            scaled(rect.down).ceil() as i32,
        ));
        let is_empty = pixels.left >= pixels.right || pixels.up >= pixels.down;
        if is_empty { Rect::ZERO } else { pixels }
    }
}

/// A box counted from the corner down left, as `glScissor` has it, for one counted from up left.
pub fn flip(rect: Rect, framebuffer_height: i32) -> Rect {
    let from_below = |edge: i32| framebuffer_height - edge;
    Rect::of_absolute(
        rect.left,
        from_below(rect.down),
        rect.right,
        from_below(rect.up),
    )
}

/// `OffscreenSurface.guiScaleSetting` — how a surface that is not the game window picks its scale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GuiScale {
    /// `FOLLOW_GAME`.
    #[default]
    Follow,
    /// `0` — the largest that leaves the UI 320 by 240 units.
    Auto,
    /// This many, or as many as leave it that.
    Fixed(i32),
}

impl GuiScale {
    /// `calculateScale` and `guiScale`. `game` is the scale of the game window. `is_unicode` is
    /// `isEnforceUnicode`, whose font is only legible at even scales.
    pub fn resolve(self, framebuffer: Size, game: f32, is_unicode: bool) -> f32 {
        let wanted = match self {
            Self::Follow => return game,
            Self::Auto => i32::MAX,
            Self::Fixed(scale) => scale,
        };
        let room = (framebuffer.width / 320).min(framebuffer.height / 240);
        let scale = wanted.min(room).max(1);
        (if is_unicode { scale + scale % 2 } else { scale }) as f32
    }
}

// ---- the context ----

/// What drawing asks of the game: its textures and its font.
///
/// [`AssetImages`](crate::gui::texture::AssetImages) answers the first two from files.
pub trait GuiHost {
    /// `ITextureSize` — how large an image is in pixels. `None` when there is none, and the
    /// [missing one](crate::gui::texture::MISSING_IMAGE) is drawn.
    fn image_size(&self, location: &str) -> Option<Size>;

    /// `Minecraft.getGuiSprites().getSprite(location)`, and how it is made to fit.
    fn atlas_sprite(&self, location: &str) -> Option<AtlasSprite>;

    /// `TexturesResource.getResource` — the texture a resource provider has at `path`.
    fn resource(&self, provider: &str, path: &str) -> Option<Texture>;

    /// `Font.lineHeight`.
    fn line_height(&self) -> f32;

    /// `Font.width`.
    fn text_width(&self, text: &str) -> f32;

    /// The same for a text that is bold, or in another font. At first the game's bold, which makes every
    /// character a unit wider.
    fn styled_width(&self, text: &str, style: &TextStyle) -> f32 {
        let bold = if style.bold == Some(true) {
            text.chars().count() as f32
        } else {
            0.0
        };
        self.text_width(text) + bold
    }

    /// `Font.getSplitter().splitLines` — the lines of a text no wider than `width`.
    fn split_lines(&self, text: &str, width: f32) -> Vec<String>;

    /// `LDLibFonts.drawText` — a line of text as triangles, where its position has it. `None` leaves it to the
    /// game, as [`HostContent::Text`]. [`Client`](crate::client::Client) answers this with its
    /// [`Fonts`](crate::client::font::Fonts).
    fn glyphs(&self, _line: &TextDraw<'_>) -> Option<Vec<(Material, Mesh)>> {
        None
    }
}

/// The arguments of `LDLibFonts.drawText`.
#[derive(Clone, Copy, Debug)]
pub struct TextDraw<'t> {
    /// The line.
    pub text: &'t str,
    /// How it is written, but for the colour.
    pub style: &'t TextStyle,
    /// Its corner up left.
    pub position: Vec2,
    /// ARGB, without the tint.
    pub color: i32,
    /// Whether it has a shadow.
    pub has_shadow: bool,
    /// Where its position is.
    pub pose: Mat4,
    /// How many pixels a unit of the surface is.
    pub gui_scale: f32,
}

/// What a frame is drawn with, besides the UI.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameInput {
    /// `mouseX` and `mouseY`, in GUI units.
    pub mouse: Vec2,
    /// `partialTick` — how far the game is into the next tick, from 0 to 1.
    pub partial_tick: f32,
    /// `level.getGameTime()`, which textures that change go by.
    pub tick: u64,
    /// `Util.getMillis()`, which text that rolls goes by.
    pub time: Duration,
}

/// `PoseStack` and `EnhancedPoseStack`. There is always one pose, at first the identity.
///
/// `translate`, `scale`, `mulPose` and `pushTransformation` are [`Self::mul`] with the matrix for it, and
/// `rotateAround` with three.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PoseStack {
    current: Mat4,
    saved: Vec<Mat4>,
}

impl PoseStack {
    /// `last().pose()`.
    pub fn last(&self) -> Mat4 {
        self.current
    }

    /// `pushPose`.
    pub fn push(&mut self) {
        self.saved.push(self.current);
    }

    /// `popPose`. False when nothing was pushed.
    pub fn pop(&mut self) -> bool {
        let saved = self.saved.pop();
        self.current = saved.unwrap_or(self.current);
        saved.is_some()
    }

    /// `mulPose` — `matrix`, and then what there was.
    pub fn mul(&mut self, matrix: Mat4) {
        self.current *= matrix;
    }

    /// `setIdentity` and `mulPose` — replaces the current pose.
    pub fn set(&mut self, matrix: Mat4) {
        self.current = matrix;
    }
}

/// Where a layer goes when it is closed, and what part of it.
#[derive(Clone, Copy)]
pub enum LayerClip<'t> {
    /// `overflowVisible` — all of it.
    None,
    /// Only what is in this box, given by its corner and its size.
    Box(Vec2, Vec2),
    /// `overflowClip` — that, where this texture is red when drawn on the box.
    Mask(&'t dyn GuiTexture, Vec2, Vec2),
}

/// `UIVisualLayer`, while it is drawn on.
struct OpenLayer {
    layer: usize,
    mask: Option<usize>,
    opacity: f32,
    clip: Option<(Vec2, Vec2)>,
}

/// The state that is a surface's own.
struct Canvas {
    surface: Surface,
    pose: PoseStack,
    /// Each within the one before. The last may be reversed, and then nothing can be drawn.
    scissors: Vec<Rect>,
    tint: i32,
    layers: Vec<OpenLayer>,
    /// Whether [`DrawPhase::Begin`] opened a layer, for each element that has not ended.
    painting: Vec<bool>,
}

impl Canvas {
    fn new(surface: Surface) -> Self {
        Self {
            surface,
            pose: PoseStack::default(),
            scissors: Vec::new(),
            tint: NO_TINT,
            layers: Vec::new(),
            painting: Vec::new(),
        }
    }

    fn target(&self) -> Target {
        match self.layers.last() {
            Some(open) => Target::Layer(open.layer),
            None => Target::Surface(self.surface.name.clone()),
        }
    }
}

/// `GUIContext.PostCall`.
type PostCall<'a> = Box<dyn FnOnce(&mut GuiContext<'a>) + 'a>;

/// Draws what is special to an element, between its background and what is in it. It has to close the
/// layers and take back the scissors it adds, for those of the element are closed after it.
pub type DrawContents<'c, 'a> = dyn FnMut(&mut GuiContext<'a>, &UIElement, &DrawFrame) + 'c;

/// `GUIContext` — a frame while it is drawn.
pub struct GuiContext<'a> {
    /// The game's textures and font.
    pub host: &'a dyn GuiHost,
    /// The time and the pointer.
    pub input: FrameInput,
    canvas: Canvas,
    /// `SurfaceStack` — those that were interrupted to draw on another.
    interrupted: Vec<Canvas>,
    batcher: DrawBatcher,
    post_calls: VecDeque<(Mat4, PostCall<'a>)>,
    pub(crate) nesting: Nesting,
}

impl<'a> GuiContext<'a> {
    /// `GUIContext.of`.
    pub fn new(host: &'a dyn GuiHost, surface: Surface, input: FrameInput) -> Self {
        Self {
            host,
            input,
            batcher: DrawBatcher::new(surface.framebuffer),
            canvas: Canvas::new(surface),
            interrupted: Vec::new(),
            post_calls: VecDeque::new(),
            nesting: Nesting::default(),
        }
    }

    /// `ModularUI.drawFrame` — draws a UI where the pose has it. `contents` is Java's
    /// `drawBackgroundAdditional` for all elements at once: tell them apart by their
    /// [`widget`](UIElement::widget).
    ///
    /// `contents` may draw another UI in turn. As in Java, where that has a context of its own, the tint
    /// of the element around it does not reach it, and neither gets the calls the other put off.
    pub fn draw_ui(&mut self, ui: &ModularUI, contents: &mut DrawContents<'_, 'a>) {
        let all = Rect::of(Position::ORIGIN, self.surface().gui_size());
        let viewport = self.scissor().unwrap_or(all);
        let outer_calls = mem::take(&mut self.post_calls);
        let outer_tint = self.set_tint(NO_TINT);
        ui.draw(self.pose(), viewport, &mut |phase, element, frame| {
            self.pose_stack().push();
            self.pose_stack().set(frame.pose);
            self.canvas.scissors.push(frame.scissor);
            let tint = self.set_tint(element.style().color());
            match phase {
                DrawPhase::Begin => self.begin(element, frame, contents),
                DrawPhase::End => self.end(element, frame),
            }
            self.set_tint(tint);
            self.pop_scissor();
            self.pose_stack().pop();
        });
        self.call_post_rendering();
        self.set_tint(outer_tint);
        self.post_calls = outer_calls;
    }

    /// `drawInBackgroundInternal`, up to the children.
    fn begin(
        &mut self,
        element: &UIElement,
        frame: &DrawFrame,
        contents: &mut DrawContents<'_, 'a>,
    ) {
        let style = element.style();
        let (at, size) = (frame.position, frame.size);
        let mask = style.overflow_clip();
        let clip = match (style.is_overflow_visible(), mask == Texture::default()) {
            (true, _) => LayerClip::None,
            (false, true) => LayerClip::Box(at, size),
            (false, false) => LayerClip::Mask(&mask, at, size),
        };
        let has_layer = matches!(clip, LayerClip::Mask(..)) || style.opacity() < 1.0;
        self.canvas.painting.push(has_layer);
        if has_layer {
            self.push_layer(style.opacity(), clip);
        }
        self.draw_texture(&style.background(), at, size);
        let hides = matches!(clip, LayerClip::Box(..));
        if hides {
            let inset = element.content_position() - element.position();
            self.push_scissor(at + inset, element.content_size());
        }
        contents(self, element, frame);
        if hides {
            self.pop_scissor();
        }
    }

    /// `drawInBackgroundInternal`, from the children on.
    fn end(&mut self, element: &UIElement, frame: &DrawFrame) {
        self.draw_texture(&element.style().overlay(), frame.position, frame.size);
        if self.canvas.painting.pop() == Some(true) {
            self.pop_layer();
        }
    }

    /// `drawTexture`.
    pub fn draw_texture(&mut self, texture: &dyn GuiTexture, position: Vec2, size: Vec2) {
        texture.draw(self, position, size);
    }

    /// Draws triangles, their positions where the pose has them. False for a mesh
    /// [`DrawBatcher::mesh`] refuses.
    pub fn draw_mesh(&mut self, material: Material, mesh: Mesh) -> bool {
        self.record(material, mesh, |_, bounds| bounds)
    }

    /// [`Self::draw_mesh`], when the shader does not change exactly the pixels between the vertices.
    /// `bounds` turns the box around those, in pixels, into what it does change.
    pub(crate) fn record(
        &mut self,
        material: Material,
        mesh: Mesh,
        bounds: impl FnOnce(&Self, Option<(Vec2, Vec2)>) -> Option<(Vec2, Vec2)>,
    ) -> bool {
        let tint = ColorUtils::to_vec4(self.canvas.tint);
        let mesh = mesh.transformed(&self.pose(), tint);
        let (min, max) = mesh.bounds();
        let scale = self.surface().gui_scale;
        let bounds = bounds(self, Some((min * scale, max * scale)));
        let scissor = self.pixel_scissor();
        self.batcher.mesh(material, mesh, bounds, scissor)
    }

    /// `GuiGraphics.drawString` — one line, in `color` as ARGB.
    pub fn draw_text(&mut self, text: &str, position: Vec2, color: i32, shadow: bool) {
        self.draw_styled(text, &TextStyle::default(), position, color, shadow);
    }

    /// The same for a text that is bold, or in another font. The colour of the style is not looked at.
    pub fn draw_styled(
        &mut self,
        text: &str,
        style: &TextStyle,
        position: Vec2,
        color: i32,
        shadow: bool,
    ) {
        if text.is_empty() {
            return;
        }
        let glyphs = self.host.glyphs(&TextDraw {
            text,
            style,
            position,
            color,
            has_shadow: shadow,
            pose: self.pose(),
            gui_scale: self.surface().gui_scale,
        });
        if let Some(glyphs) = glyphs {
            for (material, mesh) in glyphs {
                self.draw_mesh(material, mesh);
            }
            return;
        }
        let size = Vec2::new(
            self.host.styled_width(text, style),
            self.host.line_height(),
        );
        let margin = Vec2::splat(TEXT_MARGIN);
        let content = HostContent::Text {
            text: text.to_owned(),
            style: style.clone(),
            position,
            shadow,
        };
        let bounds = self.pixels(position - margin, position + size + margin);
        self.host_draw(content, color, Some(bounds));
    }

    /// Draws an item or a fluid. What it covers is not known, so nothing moves across it.
    pub(crate) fn draw_stack(&mut self, content: HostContent, color: i32) {
        self.host_draw(content, color, None);
    }

    fn host_draw(&mut self, content: HostContent, color: i32, bounds: Option<(Vec2, Vec2)>) {
        let color = match self.canvas.tint {
            NO_TINT => color,
            tint => ColorUtils::mul_color(color, tint),
        };
        let draw = HostDraw {
            content,
            pose: self.pose(),
            color,
            scissor: self.pixel_scissor(),
        };
        self.batcher.host(draw, bounds);
    }

    /// The box around a box, after the pose, in pixels.
    fn pixels(&self, min: Vec2, max: Vec2) -> (Vec2, Vec2) {
        let (min, max) = project(&self.pose(), min, max);
        (
            min * self.surface().gui_scale,
            max * self.surface().gui_scale,
        )
    }

    // ---- state ----

    /// `pose.last().pose()`.
    pub fn pose(&self) -> Mat4 {
        self.canvas.pose.last()
    }

    /// `pose`.
    pub fn pose_stack(&mut self) -> &mut PoseStack {
        &mut self.canvas.pose
    }

    /// `localMouseX` and `localMouseY` — the pointer where the pose has it. `None` when that flattens
    /// everything, and nothing is under the pointer.
    pub fn local_mouse(&self) -> Option<Vec2> {
        let pose = self.pose();
        let mouse = pose
            .inverse()
            .transform_point3(self.input.mouse.extend(0.0));
        mouse.is_finite().then(|| mouse.truncate())
    }

    /// `scissorStack.top()` — what may be drawn on, in GUI units. `None` when it is everything, and a
    /// reversed box when it is nothing.
    pub fn scissor(&self) -> Option<Rect> {
        self.canvas.scissors.last().copied()
    }

    fn pixel_scissor(&self) -> Option<Rect> {
        self.scissor().map(|rect| self.surface().scissor_box(rect))
    }

    /// `enableScissor` — draws only in this box, where the pose has it, and in the one before.
    pub fn push_scissor(&mut self, position: Vec2, size: Vec2) {
        let (min, max) = project(&self.pose(), position, position + size);
        let own = outward(min, max);
        let scissor = self.scissor().map_or(own, |outer| outer.intersects(own));
        self.canvas.scissors.push(scissor);
    }

    /// `disableScissor`. False when none was enabled.
    pub fn pop_scissor(&mut self) -> bool {
        self.canvas.scissors.pop().is_some()
    }

    /// `elementColor` — what every colour is multiplied by, as ARGB.
    pub fn tint(&self) -> i32 {
        self.canvas.tint
    }

    /// `setElementColor` — returns the one there was, for putting it back. White is `resetElementColor`.
    pub fn set_tint(&mut self, color: i32) -> i32 {
        mem::replace(&mut self.canvas.tint, color)
    }

    // ---- layers ----

    /// `pushVisualLayer` — draws on a layer of its own until [`Self::pop_layer`], which puts it down as
    /// one picture. That is how an element fades as a whole, and is cut to a shape.
    pub fn push_layer(&mut self, opacity: f32, clip: LayerClip<'_>) {
        let size = self.surface().framebuffer;
        let mask = match clip {
            LayerClip::Mask(texture, position, extent) => {
                let mask = self.batcher.take_layer(size);
                self.batcher.target(Target::Layer(mask), size, true);
                let tint = self.set_tint(NO_TINT);
                self.draw_texture(texture, position, extent);
                self.set_tint(tint);
                Some(mask)
            }
            LayerClip::None | LayerClip::Box(..) => None,
        };
        let layer = self.batcher.take_layer(size);
        self.batcher.target(Target::Layer(layer), size, true);
        self.canvas.layers.push(OpenLayer {
            layer,
            mask,
            opacity,
            clip: match clip {
                LayerClip::None => None,
                LayerClip::Box(position, extent) | LayerClip::Mask(_, position, extent) => {
                    Some((position, extent))
                }
            },
        });
    }

    /// `popVisualLayer`. False when there is no layer.
    pub fn pop_layer(&mut self) -> bool {
        let Some(open) = self.canvas.layers.pop() else {
            return false;
        };
        let size = self.surface().framebuffer;
        self.batcher.target(self.canvas.target(), size, false);
        let (quad, pose) = match open.clip {
            Some((position, extent)) => (Quad::new(position, extent), self.pose()),
            None => {
                let all = self.surface().gui_size();
                let all = Vec2::new(all.width as f32, all.height as f32);
                (Quad::new(Vec2::ZERO, all), Mat4::IDENTITY)
            }
        };
        let mut mesh = Mesh::new(VertexFormat::Plain);
        // It is premultiplied, so fading it is fading all four.
        mesh.quad(quad, &[open.opacity; 4]);
        let scale = self.surface().gui_scale;
        let mesh = mesh
            .transformed(&pose, Vec4::ONE)
            .with_uv_of_position(Vec2::new(size.width as f32, size.height as f32) / scale);
        let (min, max) = mesh.bounds();
        let material = Material::Layer {
            layer: open.layer,
            mask: open.mask,
        };
        let scissor = self.pixel_scissor();
        self.batcher
            .mesh(material, mesh, Some((min * scale, max * scale)), scissor);
        // Whoever takes them next begins with a change of target, which comes after this.
        for layer in [Some(open.layer), open.mask].into_iter().flatten() {
            self.batcher.release_layer(layer);
        }
        true
    }

    // ---- surfaces ----

    /// `UISurface.current`.
    pub fn surface(&self) -> &Surface {
        &self.canvas.surface
    }

    /// `UISurface.push` — draws on another surface, which starts out transparent, until
    /// [`Self::pop_surface`]. Pose, scissor, tint and layers start anew there.
    pub fn push_surface(&mut self, surface: Surface) {
        let size = surface.framebuffer;
        let canvas = Canvas::new(surface);
        self.batcher.target(canvas.target(), size, true);
        self.interrupted
            .push(mem::replace(&mut self.canvas, canvas));
    }

    /// `Scope.close` — goes on where the surface before was left, with any layer still open on this one
    /// put down. False on the first surface, which there always is.
    pub fn pop_surface(&mut self) -> bool {
        let Some(outer) = self.interrupted.pop() else {
            return false;
        };
        while self.pop_layer() {}
        self.canvas = outer;
        let size = self.surface().framebuffer;
        self.batcher.target(self.canvas.target(), size, false);
        true
    }

    // ---- the end ----

    /// `postRendering` — draws this once the UI is done, over all of it, with the pose there is now.
    pub fn post_rendering(&mut self, call: impl FnOnce(&mut Self) + 'a) {
        self.post_calls.push_back((self.pose(), Box::new(call)));
    }

    /// `callPostRendering`. Those that a call adds are called as well.
    fn call_post_rendering(&mut self) {
        while let Some((pose, call)) = self.post_calls.pop_front() {
            self.pose_stack().push();
            self.pose_stack().set(pose);
            call(self);
            self.pose_stack().pop();
        }
    }

    /// `UIDrawBatcher.barrier` — whatever is drawn after this comes after all that was drawn before.
    pub fn flush(&mut self) {
        self.batcher.flush();
    }

    /// `endFrame` — the frame. Surfaces and layers that are still open are closed.
    pub fn finish(mut self) -> DrawList {
        self.call_post_rendering();
        while self.pop_surface() {}
        while self.pop_layer() {}
        self.batcher.finish()
    }
}

// ---- the profiler ----

/// `UIRenderProfiler` — what drawing UIs costs, over many frames.
///
/// It counts what is in a [`DrawList`], and so what a device *will be told*, not what it did. Of Java's
/// counters these remain: draw calls, draws asked for by material, flushes, and how long the caller took
/// to build the frame. A target switch is new, for a layer is the dearest thing there is to draw.
///
/// `shaderApplies` and `bufferUploads` are gone, being one for each draw call and one for each format.
/// So are `immediateDraws`, which there are none of, and the time on the GPU, which is measured where
/// the GPU is. There is no switch either: a frame is counted when it is passed to [`Self::record`].
#[derive(Clone, Debug, Default)]
pub struct RenderProfiler {
    frames: Vec<(FrameStats, Duration)>,
}

/// `UIRenderProfiler.Stats` — how a number was spread over the frames.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// The average.
    pub mean: f64,
    /// What half the frames stay within.
    pub p50: f64,
    /// What all but one in twenty stay within.
    pub p95: f64,
    /// The least.
    pub min: f64,
    /// The most.
    pub max: f64,
}

impl RenderProfiler {
    /// `endUIFrame`. `cpu` is how long it took to build, `cpuNanos`.
    pub fn record(&mut self, list: &DrawList, cpu: Duration) {
        self.frames.push((list.stats.clone(), cpu));
    }

    /// `Result.frames`.
    pub fn frames(&self) -> usize {
        self.frames.len()
    }

    /// `Result.stats` of any number of a frame: `|frame, _| frame.draw_calls as f64`. All zero before
    /// the first frame.
    pub fn stats(&self, number: impl Fn(&FrameStats, Duration) -> f64) -> Stats {
        let numbers = self.frames.iter().map(|(frame, cpu)| number(frame, *cpu));
        let mut sorted: Vec<f64> = numbers.collect();
        sorted.sort_by(f64::total_cmp);
        let (Some(min), Some(max)) = (sorted.first(), sorted.last()) else {
            return Stats::default();
        };
        let count = sorted.len();
        let percentile = |part: f64| {
            let at = (part * count as f64).ceil() as usize;
            sorted[at.clamp(1, count) - 1]
        };
        Stats {
            mean: sorted.iter().sum::<f64>() / count as f64,
            p50: percentile(0.5),
            p95: percentile(0.95),
            min: *min,
            max: *max,
        }
    }

    /// `Result.topBreakdown` — the most frequent kinds of draw, and how many a frame has on average.
    pub fn top_breakdown(&self, limit: usize) -> Vec<(&'static str, f64)> {
        let mut totals: BTreeMap<&'static str, usize> = BTreeMap::new();
        for (name, count) in self.frames.iter().flat_map(|(frame, _)| &frame.commands) {
            *totals.entry(name).or_default() += count;
        }
        let mut totals: Vec<_> = totals.into_iter().collect();
        totals.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        totals.truncate(limit);
        let frames = self.frames.len().max(1) as f64;
        let average = |(name, count)| (name, count as f64 / frames);
        totals.into_iter().map(average).collect()
    }
}

/// A game to draw for, for the tests of this package and of the textures.
#[cfg(test)]
pub(crate) mod fixture {
    use std::collections::HashMap;

    use super::batch::{Batch, Step};
    use super::*;

    /// Letters are 6 units wide and 9 tall.
    #[derive(Default)]
    pub struct TestHost {
        pub images: HashMap<&'static str, Size>,
        pub sprites: HashMap<&'static str, AtlasSprite>,
        /// By `provider(path)`.
        pub resources: HashMap<String, Texture>,
    }

    impl GuiHost for TestHost {
        fn image_size(&self, location: &str) -> Option<Size> {
            self.images.get(location).copied()
        }

        fn atlas_sprite(&self, location: &str) -> Option<AtlasSprite> {
            self.sprites.get(location).cloned()
        }

        fn resource(&self, provider: &str, path: &str) -> Option<Texture> {
            self.resources.get(&format!("{provider}({path})")).cloned()
        }

        fn line_height(&self) -> f32 {
            9.0
        }

        fn text_width(&self, text: &str) -> f32 {
            6.0 * text.chars().count() as f32
        }

        /// As many words as fit, and at least one.
        fn split_lines(&self, text: &str, width: f32) -> Vec<String> {
            text.split_whitespace().fold(Vec::new(), |mut lines, word| {
                match lines.last_mut() {
                    Some(line) if self.text_width(&format!("{line} {word}")) <= width => {
                        *line = format!("{line} {word}");
                    }
                    _ => lines.push(word.to_owned()),
                }
                lines
            })
        }
    }

    /// 100 by 100 units.
    pub fn window(gui_scale: f32) -> Surface {
        let pixels = (100.0 * gui_scale) as i32;
        Surface::new("window", Size::of(pixels, pixels), gui_scale)
    }

    /// What `draw` draws on a [`window`] at one pixel to the unit.
    pub fn drawn(
        host: &TestHost,
        input: FrameInput,
        draw: impl FnOnce(&mut GuiContext),
    ) -> DrawList {
        let mut context = GuiContext::new(host, window(1.0), input);
        draw(&mut context);
        context.finish()
    }

    /// The vertices of one draw call, each cut off after `parts` numbers.
    pub fn vertices(list: &DrawList, batch: &Batch, parts: usize) -> Vec<Vec<f32>> {
        let format = batch.material.format();
        let all = list.vertices(format).chunks(format.stride());
        let own = all.skip(batch.base_vertex).take(batch.vertex_count);
        own.map(|vertex| vertex[..parts].to_vec()).collect()
    }

    /// `x y width height` for each quad of a draw call.
    pub fn boxes(list: &DrawList, batch: &Batch) -> Vec<[f32; 4]> {
        let corners = vertices(list, batch, 2);
        let quads = corners.chunks(4).map(|quad| {
            let (from, to) = (&quad[3], &quad[1]);
            [from[0], from[1], to[0] - from[0], to[1] - from[1]]
        });
        quads.collect()
    }

    /// One word for each step: the material, what the game draws, or `>` and the target.
    pub fn outline(list: &DrawList) -> Vec<String> {
        let word = |step: &Step| match step {
            Step::Target { target, clear } => {
                let clear = if *clear { " cleared" } else { "" };
                match target {
                    Target::Surface(name) => format!(">{name}{clear}"),
                    Target::Layer(layer) => format!(">{layer}{clear}"),
                }
            }
            Step::Draw(batch) => match &batch.material {
                Material::Image(name) | Material::Tiled(name) => {
                    format!("{} {name}", batch.material.name())
                }
                Material::Layer { layer, mask } => match mask {
                    Some(mask) => format!("layer {layer} by {mask}"),
                    None => format!("layer {layer}"),
                },
                other => other.name().to_owned(),
            },
            Step::Host(draw) => match &draw.content {
                HostContent::Text { text, .. } => format!("text {text}"),
                HostContent::Item { stack, .. } => format!("item {}", stack.id),
                HostContent::Fluid { stack, .. } => format!("fluid {}", stack["id"]),
            },
        };
        list.steps.iter().map(word).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_4;

    use glam::Vec3;

    use super::batch::Step;
    use super::fixture::{TestHost, boxes, drawn, outline, vertices, window};
    use super::*;
    use crate::gui::ui::widget::fixture::Kit;

    const RED: i32 = 0xffff_0000_u32 as i32;

    fn texture(text: &str) -> Texture {
        Texture::parse(text).unwrap_or_else(|| panic!("{text} is a texture"))
    }

    /// Draws a filled box.
    fn fill(context: &mut GuiContext, color: i32, x: f32, y: f32, size: f32) {
        context.draw_texture(&Texture::fill(color), Vec2::new(x, y), Vec2::splat(size));
    }

    fn nothing(_: &mut GuiContext, _: &UIElement, _: &DrawFrame) {}

    fn draw_ui(host: &TestHost, ui: &ModularUI) -> DrawList {
        drawn(host, FrameInput::default(), |context| {
            context.draw_ui(ui, &mut nothing);
        })
    }

    // ---- surfaces ----

    #[test]
    fn a_surface_is_measured_in_units_and_clipped_in_pixels() {
        let surface = Surface::new("a", Size::of(101, 50), 2.0);
        assert_eq!(surface.gui_size(), Size::of(51, 25));
        let boxed =
            |left, up, right, down| surface.scissor_box(Rect::of_absolute(left, up, right, down));
        assert_eq!(boxed(1, 2, 10, 20), Rect::of_absolute(2, 4, 20, 40));
        assert_eq!(boxed(-5, -5, 1000, 1000), Rect::of_absolute(0, 0, 101, 50));
        assert_eq!(boxed(10, 10, 5, 20), Rect::ZERO);
        assert_eq!(boxed(200, 0, 300, 10), Rect::ZERO);
        assert_eq!(
            boxed(i32::MIN, 0, i32::MAX, 1),
            Rect::of_absolute(0, 0, 101, 2)
        );
        // A pixel that is partly inside is inside.
        let surface = Surface::new("a", Size::of(100, 100), 1.5);
        let pixels = surface.scissor_box(Rect::of_absolute(1, 1, 2, 2));
        assert_eq!(pixels, Rect::of_absolute(1, 1, 3, 3));
        assert_eq!(flip(pixels, 100), Rect::of_absolute(1, 97, 3, 99));
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let surface = Surface::new("a", Size::of(0, -3), scale);
            assert_eq!(
                (surface.gui_size(), surface.gui_scale),
                (Size::of(1, 1), 1.0)
            );
        }
    }

    /// `OffscreenSurface.calculateScale`, loop and all.
    fn java_scale(requested: i32, width: i32, height: i32, is_unicode: bool) -> i32 {
        let mut scale = 1;
        while scale != requested
            && scale < width
            && scale < height
            && width / (scale + 1) >= 320
            && height / (scale + 1) >= 240
        {
            scale += 1;
        }
        if is_unicode && scale % 2 != 0 {
            scale += 1;
        }
        scale
    }

    #[test]
    fn a_surface_picks_its_scale_as_the_game_does() {
        for (width, height) in [(1, 1), (640, 479), (640, 480), (1920, 1080), (3840, 2160)] {
            for is_unicode in [false, true] {
                let resolve =
                    |scale: GuiScale| scale.resolve(Size::of(width, height), 3.5, is_unicode);
                let expect = |requested| java_scale(requested, width, height, is_unicode) as f32;
                assert_eq!(resolve(GuiScale::Follow), 3.5);
                assert_eq!(resolve(GuiScale::Auto), expect(0));
                for fixed in 1..9 {
                    assert_eq!(
                        resolve(GuiScale::Fixed(fixed)),
                        expect(fixed),
                        "{width} {fixed}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_first_surface_cannot_be_left() {
        let list = drawn(&TestHost::default(), FrameInput::default(), |context| {
            assert!(!context.pop_surface());
            assert!(!context.pop_layer());
            assert!(!context.pop_scissor());
            assert!(!context.pose_stack().pop());
            assert_eq!(context.surface().name, "window");
            fill(context, RED, 1.0, 2.0, 3.0);
        });
        assert_eq!(outline(&list), ["fill"]);
        assert_eq!(
            boxes(&list, list.batches().next().unwrap()),
            [[1.0, 2.0, 3.0, 3.0]]
        );
    }

    #[test]
    fn another_surface_starts_anew_and_leaves_the_first_as_it_was() {
        let list = drawn(&TestHost::default(), FrameInput::default(), |context| {
            context
                .pose_stack()
                .mul(Mat4::from_translation(Vec3::X * 10.0));
            context.push_scissor(Vec2::ZERO, Vec2::splat(5.0));
            context.set_tint(RED);
            context.push_layer(0.5, LayerClip::None);

            context.push_surface(Surface::new("inner", Size::of(20, 20), 2.0));
            assert_eq!((context.pose(), context.scissor()), (Mat4::IDENTITY, None));
            fill(context, -1, 0.0, 0.0, 8.0);
            // Outside of this one, though inside the first.
            fill(context, -1, 15.0, 0.0, 8.0);
            context.push_surface(Surface::new("innermost", Size::of(8, 8), 1.0));
            // Left open.
            context.push_layer(0.25, LayerClip::None);
            fill(context, -1, 0.0, 0.0, 8.0);
            assert!(context.pop_surface());
            assert_eq!(context.surface().name, "inner");
            assert!(context.pop_surface());

            assert_eq!(context.scissor(), Some(Rect::of_absolute(10, 0, 15, 5)));
            assert_eq!(context.tint(), RED);
            // And it can be drawn as the picture it is.
            let size = Vec2::splat(5.0);
            context.draw_mesh(Material::Image("inner".into()), {
                let mut mesh = Mesh::new(VertexFormat::Plain);
                mesh.quad(Quad::new(Vec2::ZERO, size), &[1.0; 4]);
                mesh
            });
        });
        assert_eq!(
            outline(&list),
            [
                ">0 cleared",
                ">inner cleared",
                "fill",
                ">innermost cleared",
                ">1 cleared",
                "fill",
                ">innermost",
                "layer 1",
                ">inner",
                ">0",
                "image inner",
                ">window",
                "layer 0",
            ]
        );
        assert_eq!(list.layers, [Size::of(100, 100), Size::of(8, 8)]);
        let batches: Vec<_> = list.batches().collect();
        assert_eq!(boxes(&list, batches[0]), [[0.0, 0.0, 8.0, 8.0]]);
        // Moved and red, as before the interruption.
        assert_eq!(
            vertices(&list, batches[3], 9)[3],
            [10.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]
        );
    }

    // ---- the state ----

    #[test]
    fn a_pose_applies_to_what_is_inside_of_it() {
        let mut pose = PoseStack::default();
        pose.mul(Mat4::from_translation(Vec3::X * 10.0));
        pose.push();
        pose.mul(Mat4::from_scale(Vec3::splat(2.0)));
        assert_eq!(
            pose.last().transform_point3(Vec3::ONE),
            Vec3::new(12.0, 2.0, 2.0)
        );
        assert!(pose.pop());
        assert_eq!(
            pose.last().transform_point3(Vec3::ONE),
            Vec3::new(11.0, 1.0, 1.0)
        );
        assert!(!pose.pop());
        assert_eq!(pose.last(), Mat4::from_translation(Vec3::X * 10.0));
    }

    #[test]
    fn the_pointer_is_found_through_the_pose() {
        let input = FrameInput {
            mouse: Vec2::new(30.0, 40.0),
            ..FrameInput::default()
        };
        drawn(&TestHost::default(), input, |context| {
            context
                .pose_stack()
                .mul(Mat4::from_translation(Vec3::X * 10.0));
            context.pose_stack().mul(Mat4::from_scale(Vec3::splat(2.0)));
            assert_eq!(context.local_mouse(), Some(Vec2::new(10.0, 20.0)));
            context.pose_stack().mul(Mat4::from_scale(Vec3::ZERO));
            assert_eq!(context.local_mouse(), None);
        });
    }

    #[test]
    fn a_scissor_is_within_the_one_before_and_around_what_is_turned() {
        drawn(&TestHost::default(), FrameInput::default(), |context| {
            context.push_scissor(Vec2::new(10.5, 10.5), Vec2::splat(20.0));
            assert_eq!(context.scissor(), Some(Rect::of_absolute(10, 10, 31, 31)));
            context.push_scissor(Vec2::ZERO, Vec2::splat(20.0));
            assert_eq!(context.scissor(), Some(Rect::of_absolute(10, 10, 20, 20)));
            assert!(context.pop_scissor() && context.pop_scissor());
            context.pose_stack().set(Mat4::from_rotation_z(FRAC_PI_4));
            // The corners are straight above each other, so two of them make a box without a width.
            context.push_scissor(Vec2::ZERO, Vec2::splat(10.0));
            assert_eq!(context.scissor(), Some(Rect::of_absolute(-8, 0, 8, 15)));
        });
    }

    #[test]
    fn nothing_is_drawn_where_scissors_exclude_each_other() {
        let list = drawn(&TestHost::default(), FrameInput::default(), |context| {
            context.push_scissor(Vec2::ZERO, Vec2::splat(10.0));
            context.push_scissor(Vec2::splat(50.0), Vec2::splat(10.0));
            fill(context, RED, 0.0, 0.0, 100.0);
            context.draw_text("text", Vec2::splat(50.0), -1, false);
            context.draw_texture(&texture("sdf(#fff, 4)"), Vec2::ZERO, Vec2::splat(100.0));
        });
        assert_eq!(list, DrawList::default());
    }

    #[test]
    fn a_tint_reaches_vertices_and_what_the_game_draws() {
        let list = drawn(&TestHost::default(), FrameInput::default(), |context| {
            context.set_tint(0x80ff_0000_u32 as i32);
            fill(context, -1, 0.0, 0.0, 10.0);
            context.draw_text("text", Vec2::ZERO, -1, false);
            context.draw_text("", Vec2::ZERO, -1, false);
        });
        let batch = list.batches().next().unwrap();
        assert_eq!(
            vertices(&list, batch, 9)[0][5..],
            [1.0, 0.0, 0.0, 128.0 / 255.0]
        );
        let Some(Step::Host(text)) = list.steps.last() else {
            panic!("{:?}", list.steps);
        };
        assert_eq!(text.color, 0x80ff_0000_u32 as i32);
        assert_eq!(outline(&list), ["fill", "text text"]);
    }

    // ---- layers ----

    #[test]
    fn a_layer_is_put_down_faded_where_it_was_cut() {
        let list = drawn(&TestHost::default(), FrameInput::default(), |context| {
            context
                .pose_stack()
                .mul(Mat4::from_translation(Vec3::X * 10.0));
            context.push_layer(0.5, LayerClip::Box(Vec2::ZERO, Vec2::new(20.0, 40.0)));
            fill(context, RED, 0.0, 0.0, 50.0);
            assert!(context.pop_layer());
        });
        assert_eq!(outline(&list), [">0 cleared", "fill", ">window", "layer 0"]);
        let layer = list.batches().last().unwrap();
        // It shows what is at the same place on the layer: a tenth is ten of a hundred pixels.
        let half = [0.5; 4];
        let corner = |x: f32, y: f32| [&[x, y, 0.0, x / 100.0, y / 100.0], &half[..]].concat();
        assert_eq!(
            vertices(&list, layer, 9),
            [
                corner(10.0, 40.0),
                corner(30.0, 40.0),
                corner(30.0, 0.0),
                corner(10.0, 0.0)
            ]
        );
    }

    #[test]
    fn a_layer_that_is_not_cut_covers_the_surface_whatever_the_pose() {
        let host = TestHost::default();
        let mut context = GuiContext::new(&host, window(2.0), FrameInput::default());
        context
            .pose_stack()
            .mul(Mat4::from_translation(Vec3::X * 10.0));
        context.push_layer(1.0, LayerClip::None);
        context.pop_layer();
        let list = context.finish();
        let batch = list.batches().next().unwrap();
        assert_eq!(boxes(&list, batch), [[0.0, 0.0, 100.0, 100.0]]);
        assert_eq!(vertices(&list, batch, 5)[1], [100.0, 100.0, 0.0, 1.0, 1.0]);
        assert_eq!(list.layers, [Size::of(200, 200)]);
    }

    #[test]
    fn a_mask_is_drawn_first_and_without_the_tint() {
        let list = drawn(&TestHost::default(), FrameInput::default(), |context| {
            context.set_tint(RED);
            let mask = texture("rect(#fff, 5)");
            context.push_layer(1.0, LayerClip::Mask(&mask, Vec2::ZERO, Vec2::splat(20.0)));
            fill(context, -1, 0.0, 0.0, 50.0);
            context.pop_layer();
        });
        assert_eq!(
            outline(&list),
            [
                ">0 cleared",
                "fill",
                ">1 cleared",
                "fill",
                ">window",
                "layer 1 by 0"
            ]
        );
        let colors: Vec<_> = list
            .batches()
            .map(|batch| vertices(&list, batch, 9)[0][5..].to_vec())
            .collect();
        let (white, red) = ([1.0; 4], [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(colors, [white, red, white]);
    }

    // ---- a UI ----

    #[test]
    fn a_styled_element_comes_out_as_vertices() {
        let kit = Kit::new();
        let root = kit.element("root", "width: 100; height: 100");
        let card = kit.child(
            &root,
            "card",
            "position: absolute; left: 10; top: 20; width: 30; height: 8",
        );
        let ui = kit.run(
            &root,
            100,
            100,
            "#card { background: #ff8000; overlay: border(-1, #fff); color: #80ffffff; }",
        );
        assert_eq!(card.style().background(), texture("#ff8000"));
        let list = draw_ui(&TestHost::default(), &ui);
        assert_eq!(outline(&list), ["fill"], "both are of one colour each");
        let batch = list.batches().next().unwrap();
        let half = 128.0 / 255.0;
        #[rustfmt::skip]
        assert_eq!(vertices(&list, batch, 9)[..4], [
            [10.0, 28.0, 0.0, 0.0, 0.0, 1.0, half, 0.0, half],
            [40.0, 28.0, 0.0, 0.0, 0.0, 1.0, half, 0.0, half],
            [40.0, 20.0, 0.0, 0.0, 0.0, 1.0, half, 0.0, half],
            [10.0, 20.0, 0.0, 0.0, 0.0, 1.0, half, 0.0, half],
        ]);
        assert_eq!(
            boxes(&list, batch)[1..3],
            [[10.0, 20.0, 29.0, 1.0], [10.0, 21.0, 1.0, 7.0]]
        );
        assert_eq!(list.indices.len(), 5 * 6);
    }

    #[test]
    fn an_overlay_is_over_the_children_and_contents_are_under_them() {
        let kit = Kit::new();
        let root = kit.element(
            "root",
            "width: 100; height: 100; background: #f00; overlay: icon(play)",
        );
        kit.child(
            &root,
            "child",
            "width: 50; height: 50; background: icon(stop); color: #f00",
        );
        let ui = kit.run(&root, 100, 100, "");
        let host = TestHost {
            images: [
                ("ldlib2:textures/gui/icon/play.png", Size::of(16, 16)),
                ("ldlib2:textures/gui/icon/stop.png", Size::of(16, 16)),
            ]
            .into(),
            ..TestHost::default()
        };
        let list = drawn(&host, FrameInput::default(), |context| {
            context.draw_ui(&ui, &mut |context, element, frame| {
                assert_eq!(context.pose(), frame.pose);
                context.draw_text(&element.id(), frame.position, -1, false);
            });
            assert_eq!((context.tint(), context.scissor()), (NO_TINT, None));
            assert_eq!(context.pose(), Mat4::IDENTITY);
        });
        assert_eq!(
            outline(&list),
            [
                "fill",
                "text root",
                "image ldlib2:textures/gui/icon/stop.png",
                "text child",
                "image ldlib2:textures/gui/icon/play.png",
            ]
        );
        let texts = list.steps.iter().filter_map(|step| match step {
            Step::Host(draw) => Some(draw.color),
            _ => None,
        });
        assert_eq!(texts.collect::<Vec<_>>(), [-1, RED]);
    }

    #[test]
    fn what_hides_its_overflow_cuts_contents_and_children_at_its_padding() {
        let kit = Kit::new();
        let root = kit.element(
            "root",
            "width: 40; height: 40; padding-all: 5; overflow: hidden; background: #fff",
        );
        kit.child(
            &root,
            "child",
            "width: 90; height: 90; flex-shrink: 0; background: #f00",
        );
        let ui = kit.run(&root, 100, 100, "");
        let origin = root.position();
        let list = drawn(&TestHost::default(), FrameInput::default(), |context| {
            context.draw_ui(&ui, &mut |context, element, frame| {
                if &*element.id() == "root" {
                    fill(context, -1, frame.position.x, frame.position.y, 90.0);
                }
            });
        });
        let (x, y) = (origin.x as i32, origin.y as i32);
        let inner = Rect::of_absolute(x + 5, y + 5, x + 35, y + 35);
        let scissors: Vec<_> = list.batches().map(|batch| batch.scissor).collect();
        assert_eq!(scissors, [None, Some(inner)]);
        assert_eq!(list.batches().last().unwrap().vertex_count, 8);
    }

    #[test]
    fn a_fading_element_is_a_layer_and_so_is_one_with_a_mask() {
        let kit = Kit::new();
        let root = kit.element("root", "width: 100; height: 100");
        let side = "width: 40; height: 40; background: #f00;";
        kit.child(&root, "faded", &format!("{side} opacity: 0.5"));
        let masked = kit.child(
            &root,
            "masked",
            &format!("{side} overflow: hidden; overflow-clip: rect(#fff, 5)"),
        );
        kit.child(&masked, "inner", &format!("{side} opacity: 0.25"));
        // Without its overflow hidden the mask does nothing.
        kit.child(
            &root,
            "plain",
            "width: 5; height: 5; background: #f00; overflow-clip: #fff",
        );
        let ui = kit.run(&root, 100, 100, "");
        let list = draw_ui(&TestHost::default(), &ui);
        let steps = outline(&list);
        let faded = [">0 cleared", "fill", ">window", "layer 0"];
        let masked = [
            ">0 cleared",
            "fill",
            ">1 cleared",
            "fill",
            ">2 cleared",
            "fill",
            ">1",
            "layer 2",
            ">window",
            "layer 1 by 0",
        ];
        let position = |part: &[&str]| {
            steps
                .windows(part.len())
                .position(|window| window == part)
                .unwrap_or_else(|| panic!("{part:?} in {steps:?}"))
        };
        assert!(position(&faded) < position(&masked));
        assert_eq!(list.layers.len(), 3, "the first is used twice");
        let opacity = |at: usize| vertices(&list, list.batches().nth(at).unwrap(), 9)[0][5];
        assert_eq!(opacity(1), 0.5);
    }

    #[test]
    fn what_is_put_off_is_drawn_last_where_it_was_asked_for() {
        let kit = Kit::new();
        let root = kit.element("root", "width: 100; height: 100");
        kit.child(&root, "a", "width: 100; height: 50; color: #f00");
        kit.child(&root, "b", "width: 100; height: 50; background: icon(stop)");
        let ui = kit.run(&root, 100, 100, "");
        let host = TestHost::default();
        let list = drawn(&host, FrameInput::default(), |context| {
            context.draw_ui(&ui, &mut |context, element, _| {
                if &*element.id() != "a" {
                    return;
                }
                context
                    .pose_stack()
                    .mul(Mat4::from_translation(Vec3::X * 7.0));
                context.post_rendering(|context| {
                    context.push_scissor(Vec2::ZERO, Vec2::ONE);
                    fill(context, -1, 0.0, 40.0, 30.0);
                    context.pop_scissor();
                    fill(context, -1, 0.0, 40.0, 30.0);
                    context.post_rendering(|context| fill(context, RED, 1.0, 41.0, 1.0));
                });
            });
            context.post_rendering(|_| {});
        });
        assert_eq!(outline(&list), ["image minecraft:missingno", "fill"]);
        let last = list.batches().last().unwrap();
        assert_eq!(
            boxes(&list, last),
            [[7.0, 40.0, 30.0, 30.0], [8.0, 41.0, 1.0, 1.0]]
        );
        assert_eq!(
            vertices(&list, last, 9)[0][5..],
            [1.0; 4],
            "the tint is over"
        );
    }

    #[test]
    fn a_ui_within_another_leaves_what_that_one_put_off() {
        let kit = Kit::new();
        let inner = kit.element("inner", "width: 100; height: 100; background: #0f0");
        let inner = kit.run(&inner, 100, 100, "");
        let root = kit.element("root", "width: 100; height: 100; color: #f00");
        kit.child(
            &root,
            "child",
            "width: 100; height: 100; background: icon(stop)",
        );
        let ui = kit.run(&root, 100, 100, "");
        let post = |text: &'static str| {
            move |context: &mut GuiContext| {
                context.draw_text(text, Vec2::ZERO, -1, false);
            }
        };
        let host = TestHost::default();
        let list = drawn(&host, FrameInput::default(), |context| {
            context.draw_ui(&ui, &mut |context, element, _| {
                if &*element.id() == "root" {
                    context.post_rendering(post("outer"));
                    context.draw_ui(&inner, &mut |context, _, _| {
                        context.post_rendering(post("inner"));
                    });
                    assert_eq!(context.tint(), RED);
                }
            });
        });
        assert_eq!(
            outline(&list),
            [
                "fill",
                "text inner",
                "image minecraft:missingno",
                "text outer"
            ]
        );
        let colors = list.steps.iter().filter_map(|step| match step {
            Step::Host(draw) => Some(draw.color),
            _ => None,
        });
        assert_eq!(
            colors.collect::<Vec<_>>(),
            [-1, -1],
            "neither has the tint of the root"
        );
    }

    #[test]
    fn a_ui_goes_where_the_pose_has_it_and_no_further_than_the_scissor() {
        let kit = Kit::new();
        let root = kit.element("root", "width: 100; height: 100; background: #f00");
        let ui = kit.run(&root, 100, 100, "");
        let list = drawn(&TestHost::default(), FrameInput::default(), |context| {
            context.pose_stack().mul(Mat4::from_scale(Vec3::splat(0.5)));
            context.push_scissor(Vec2::ZERO, Vec2::splat(20.0));
            context.draw_ui(&ui, &mut nothing);
        });
        let batch = list.batches().next().unwrap();
        assert_eq!(boxes(&list, batch), [[0.0, 0.0, 50.0, 50.0]]);
        assert_eq!(batch.scissor, Some(Rect::of_absolute(0, 0, 10, 10)));
    }

    #[test]
    fn rows_of_boxes_and_labels_take_one_draw_call() {
        let kit = Kit::new();
        let root = kit.element("root", "width: 100; height: 100");
        for row in 0..5 {
            kit.child(
                &root,
                &row.to_string(),
                "width: 100; height: 20; background: sdf(#f00, 3, 1, #fff)",
            );
        }
        let ui = kit.run(&root, 100, 100, "");
        let host = TestHost::default();
        let mut context = GuiContext::new(&host, window(4.0), FrameInput::default());
        context.draw_ui(&ui, &mut |context, element, frame| {
            context.draw_text(&element.id(), frame.position + 6.0, -1, true);
        });
        let list = context.finish();
        assert_eq!((list.stats.draw_calls, list.stats.host_draws), (1, 6));
        assert_eq!(list.batches().next().unwrap().vertex_count, 20);
    }

    // ---- the profiler ----

    #[test]
    fn a_profiler_sums_up_what_the_frames_were_made_of() {
        let host = TestHost::default();
        let mut profiler = RenderProfiler::default();
        assert_eq!(
            profiler.stats(|frame, _| frame.draw_calls as f64),
            Stats::default()
        );
        assert_eq!(profiler.top_breakdown(3), []);
        for texts in 0..20 {
            let list = drawn(&host, FrameInput::default(), |context| {
                fill(context, RED, 0.0, 0.0, 100.0);
                for _ in 0..texts {
                    context.draw_text("a", Vec2::ZERO, -1, false);
                }
            });
            profiler.record(&list, Duration::from_nanos(texts));
        }
        assert_eq!(profiler.frames(), 20);
        let host_draws = profiler.stats(|frame, _| frame.host_draws as f64);
        let expected = Stats {
            mean: 9.5,
            p50: 9.0,
            p95: 18.0,
            min: 0.0,
            max: 19.0,
        };
        assert_eq!(host_draws, expected);
        assert_eq!(profiler.stats(|_, cpu| cpu.as_nanos() as f64), expected);
        assert_eq!(profiler.top_breakdown(3), [("text", 9.5), ("fill", 1.0)]);
        assert_eq!(profiler.top_breakdown(1), [("text", 9.5)]);
    }
}
