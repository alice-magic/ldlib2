//! `gui.ui.rendering.batch` — draws collected as vertices, and replayed as few draw calls.
//!
//! The Java package intercepts `RenderType.draw` while a UI renders, keeps the vertices and the GL
//! state, and replays them later with whatever can share a draw call merged. Only draws whose pixels
//! do not overlap change places, so the frame looks as if nothing had been kept back. That is all here,
//! and it ends in a [`DrawList`]: buffers to upload, and the [`Step`]s to take in order.
//!
//! # The vertex format
//!
//! Everything is `f32`, in one buffer per [`VertexFormat`], and [`VertexFormat::attributes`] is the
//! layout. It is not a struct per format because a crate cannot implement another's `Pod` for a struct
//! of a third: a `Vec<f32>` is what every device API takes as bytes without help from here.
//!
//! There are three formats and not one. A rounded box whose edge a shader works out needs twenty
//! floats, in every vertex so that boxes of different shapes share a draw call, and a glyph-sized sprite
//! should not pay for them. Java's fourth, position and colour alone, is [`VertexFormat::Plain`] with
//! its texture coordinate left at zero.
//!
//! Positions are in GUI units with the pose applied, `y` down, and `z` the z-index. No material tests
//! depth. Colours are red, green, blue and alpha from 0 to 1, not premultiplied, with the tint applied.
//!
//! # What each class became
//!
//! | Java | Rust |
//! |---|---|
//! | `UIBatchPlanner` | `plan`, the same rule and the same grid |
//! | `UIDrawBatcher` | [`DrawBatcher`] |
//! | `RenderType`, `BatchableRenderTypes` | [`Material`]. All of them can be batched, for there is no other kind |
//! | `BatchState` | the scissor box, which is all of it that still varies: see below |
//! | `DrawBounds`, `DrawVertices` | the `bounds` a draw is recorded with. A render type's callback could only compute them from the vertices; whoever records a draw knows them |
//! | `SdfRectBounds` | [`sdf_bounds`] |
//! | `UIBatching.flush` | [`DrawBatcher::flush`] |
//! | `GlTracker`, `UIBatching.drawImmediately`, `suspend`, `barrierBeforeApply` | gone. They guard against code that calls GL behind the batcher's back, and there is no GL |
//! | `capturePlan` | the [`DrawList`] can be printed |
//!
//! Of the forty fields of a `BatchState`, blending belongs to the [`Material`]; depth, stencil, fog and
//! the matrices are the same for a whole UI; the viewport changes only with the [`Target`], which
//! nothing is moved across; and the shader colour is multiplied into the vertices. So differently
//! tinted elements share a draw call, which in Java they do not.
//!
//! # Capacity
//!
//! Java's arena grows without end. Indices here are 16 bits, which every device takes, so a [`Batch`]
//! has at most [`MAX_BATCH_VERTICES`]. What does not fit starts another batch of the same material.

use std::collections::BTreeMap;
use std::mem;
use std::ops::Range;

use glam::{Mat4, Vec2, Vec3, Vec4, Vec4Swizzles};
use serde_json::Value;

use crate::math::{Rect, Size};
use crate::utils::data::ItemStack;
use crate::utils::xml::TextStyle;

/// The most vertices one draw call can have: what a 16-bit index can name.
pub const MAX_BATCH_VERTICES: usize = 1 << 16;

/// `SdfRectBounds.SLACK` — pixels added against rounding differences between this and a GPU.
const SDF_SLACK: f32 = 0.5;
/// The shader never blurs an edge over less.
const SDF_MIN_BLUR: f32 = 1e-3;
/// `SDFRectTexture.AA_MARGIN` — how far the quad reaches past its shape, for the edge to fade out on.
pub const SDF_MARGIN: f32 = 1.0;
/// Past this a pixel position says nothing, and the draw counts as covering everything.
const BOUNDS_LIMIT: f32 = 1e8;

// ---- vertices ----

/// `VertexFormat` — what a vertex is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertexFormat {
    /// `POSITION_TEX_COLOR`.
    Plain,
    /// `LDLibShaders.SPRITE_WRAP_VERTEX_FORMAT`.
    Tiled,
    /// `LDLibShaders.SDF_RECT_VERTEX_FORMAT`.
    Sdf,
}

/// Where the colours start in every format, after a position and a texture coordinate.
const COLORS_AT: usize = 5;

impl VertexFormat {
    /// The formats, in the order of [`DrawList::buffers`].
    pub const ALL: [Self; 3] = [Self::Plain, Self::Tiled, Self::Sdf];

    /// The attributes in order, by the names Java's shaders have for them, and how many `f32` each is.
    /// They are packed: the first begins where the one before it ends.
    pub const fn attributes(self) -> &'static [(&'static str, usize)] {
        match self {
            Self::Plain => &[("Position", 3), ("UV0", 2), ("Color", 4)],
            // `UVBounds` is the part of the image that repeats: u and v where it starts, u and v where
            // it ends. `WrapMode` is 0 to clamp, 1 to repeat, 2 to repeat mirrored.
            Self::Tiled => &[
                ("Position", 3),
                ("UV0", 2),
                ("Color", 4),
                ("UVBounds", 4),
                ("WrapMode", 1),
            ],
            // `LocalPos` is from the middle of the shape. `Shape` is half its width, half its height and
            // the width of the border.
            Self::Sdf => &[
                ("Position", 3),
                ("LocalPos", 2),
                ("FillColor", 4),
                ("BorderColor", 4),
                ("Radius", 4),
                ("Shape", 3),
            ],
        }
    }

    /// `getVertexSize`, in `f32`.
    pub fn stride(self) -> usize {
        self.attributes().iter().map(|(_, size)| size).sum()
    }

    /// How many colours it has, from [`COLORS_AT`] on.
    fn colors(self) -> usize {
        match self {
            Self::Plain | Self::Tiled => 1,
            Self::Sdf => 2,
        }
    }
}

/// `MeshData` — the triangles of one draw, before they are merged with others.
#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    format: VertexFormat,
    vertices: Vec<f32>,
    indices: Vec<u16>,
}

/// A rectangle and the part of an image that goes on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    /// Its corner up left.
    pub position: Vec2,
    /// How large it is.
    pub size: Vec2,
    /// The texture coordinates there, and at the corner down right.
    pub uv: [Vec2; 2],
}

impl Quad {
    /// One without an image, or with all of it.
    pub fn new(position: Vec2, size: Vec2) -> Self {
        Self {
            position,
            size,
            uv: [Vec2::ZERO, Vec2::ONE],
        }
    }
}

impl Mesh {
    /// An empty mesh.
    pub fn new(format: VertexFormat) -> Self {
        Self {
            format,
            vertices: Vec::new(),
            indices: Vec::new(),
        }
    }

    /// `vertexCount`.
    pub fn vertex_count(&self) -> usize {
        self.vertices.len() / self.format.stride()
    }

    /// `addVertex` — returns the index of the new vertex. `rest` is what the format has after the
    /// texture coordinate, the colour first. What is missing from it is zero.
    ///
    /// A mesh past [`MAX_BATCH_VERTICES`] is refused when it is drawn, so there is no need to count.
    pub fn vertex(&mut self, position: Vec2, uv: Vec2, rest: &[f32]) -> u16 {
        let index = self.vertex_count().min(MAX_BATCH_VERTICES - 1) as u16;
        let rest = rest.iter().copied().chain(std::iter::repeat(0.0));
        self.vertices
            .extend([position.x, position.y, 0.0, uv.x, uv.y]);
        self.vertices
            .extend(rest.take(self.format.stride() - COLORS_AT));
        index
    }

    /// Three vertices, counterclockwise on screen.
    pub fn triangle(&mut self, corners: [u16; 3]) {
        self.indices.extend(corners);
    }

    /// Four vertices and the two triangles between them, in the order Java has them: down left, down
    /// right, up right, up left. Every vertex gets the same `rest`.
    pub fn quad(&mut self, quad: Quad, rest: &[f32]) {
        let (from, to) = (quad.position, quad.position + quad.size);
        let [uv_from, uv_to] = quad.uv;
        let corners = [
            (Vec2::new(from.x, to.y), Vec2::new(uv_from.x, uv_to.y)),
            (to, uv_to),
            (Vec2::new(to.x, from.y), Vec2::new(uv_to.x, uv_from.y)),
            (from, uv_from),
        ];
        let [a, b, c, d] = corners.map(|(position, uv)| self.vertex(position, uv, rest));
        self.triangle([a, b, c]);
        self.triangle([c, d, a]);
    }

    /// This mesh where `pose` puts it, with its colours multiplied by `tint`.
    pub fn transformed(mut self, pose: &Mat4, tint: Vec4) -> Self {
        let colors = COLORS_AT..COLORS_AT + 4 * self.format.colors();
        for vertex in self.vertices.chunks_exact_mut(self.format.stride()) {
            let position = pose.transform_point3(Vec3::from_slice(vertex));
            position.write_to_slice(vertex);
            for color in vertex[colors.clone()].as_chunks_mut().0 {
                *color = (Vec4::from_array(*color) * tint).to_array();
            }
        }
        self
    }

    /// This mesh showing what lies under it in an image that covers the whole surface, `extent` in size.
    pub(super) fn with_uv_of_position(mut self, extent: Vec2) -> Self {
        for vertex in self.vertices.chunks_exact_mut(self.format.stride()) {
            let uv = Vec2::from_slice(vertex) / extent;
            uv.write_to_slice(&mut vertex[3..COLORS_AT]);
        }
        self
    }

    /// `UIDrawBatcher.vertexBounds` — the corners of the box around it. Reversed when it is empty.
    pub fn bounds(&self) -> (Vec2, Vec2) {
        let positions = self.vertices.chunks_exact(self.format.stride());
        positions.map(Vec2::from_slice).fold(
            (Vec2::INFINITY, Vec2::NEG_INFINITY),
            |(min, max), position| (min.min(position), max.max(position)),
        )
    }

    /// `supported` — whether it is whole triangles between vertices it has, all of them numbers.
    fn is_valid(&self) -> bool {
        let count = self.vertex_count();
        count <= MAX_BATCH_VERTICES
            && self.indices.len().is_multiple_of(3)
            && self.indices.iter().all(|index| usize::from(*index) < count)
            && self.vertices.iter().all(|part| part.is_finite())
    }
}

/// `SdfRectBounds.quad` — the box, in pixels, around what the shader changes of a rounded box. That is
/// less than its quad, whose margin it mostly leaves alone, and so more can be moved past it.
///
/// It holds where all four radii are the same. Otherwise the distance the shader goes by jumps where
/// the corners meet, and the whole quad counts. `None` when `pose` flattens the box.
pub fn sdf_bounds(pose: &Mat4, center: Vec2, half: Vec2, scale: f32) -> Option<(Vec2, Vec2)> {
    let (x, y) = (pose.x_axis.xy() * scale, pose.y_axis.xy() * scale);
    let area = x.perp_dot(y).abs();
    // The steps in the box's own space for one pixel across and one down. The blur is half their sum.
    let steps = Vec2::new(y.y, x.y).length() + Vec2::new(y.x, x.x).length();
    let reach = 0.5 * steps / area + SDF_MIN_BLUR;
    if !reach.is_finite() {
        return None;
    }
    let half = half + reach.min(SDF_MARGIN);
    let center = pose.transform_point3(center.extend(0.0)).truncate() * scale;
    let extent = x.abs() * half.x + y.abs() * half.y + SDF_SLACK;
    Some((center - extent, center + extent))
}

// ---- what is drawn ----

/// How a material's pixels go onto what is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    /// `TRANSLUCENT_TRANSPARENCY`: colour by alpha, over one minus alpha. Alpha itself is added by one,
    /// so that a layer comes out premultiplied.
    Translucent,
    /// `PREMULTIPLIED_TRANSPARENCY`: colour as it is, over one minus alpha.
    Premultiplied,
}

/// `RenderType` — which shader draws a mesh, and with what.
#[derive(Clone, Debug, PartialEq)]
pub enum Material {
    /// `guiOverlay` and `rect`: the vertices' colour.
    Fill,
    /// `gui_texture`: this image times the colour, sampled nearest. It is a resource location, or the
    /// name of an offscreen [`Surface`](super::Surface).
    Image(String),
    /// `sprite_blit_batched`: the same, with the texture coordinate wrapped into `UVBounds`.
    ///
    /// Java's shader discards what is less than a tenth opaque. This is also for vanilla sprites, which
    /// Java draws with `gui_texture`, and that discards only what has no alpha at all. A shader for both
    /// has to do the same, or faint sprites lose pixels.
    Tiled(String),
    /// `sdf_rect_batched`: a rounded box with a border, smooth at its edges.
    Sdf,
    /// `ldlib_sdf_text` and `ldlib_raster_text`: letters, from a page of
    /// [`client::font`](crate::client::font). The red of the image is how opaque the vertices' colour is, or
    /// how far it is to the outline.
    Glyphs {
        /// The image, by [`PageId::name`](crate::client::font::atlas::PageId::name).
        page: String,
        /// Whether it is a field. That is sampled smoothly, and its shader takes `Sharpness` and `Weight`
        /// from the [`FontConfig`](crate::client::config::FontConfig).
        is_field: bool,
    },
    /// The custom shader `ShaderTexture` names, with the two uniforms it is given.
    Shader {
        /// Which one.
        location: String,
        /// `U_GuiRect`: position and size.
        rect: Vec4,
        /// `U_GuiMouse`, in the same space.
        mouse: Vec2,
    },
    /// `visual_layer`: what was drawn on [`Target::Layer`], times the colour, times the red of the
    /// mask if there is one.
    Layer {
        /// Which layer.
        layer: usize,
        /// The layer that its mask is on.
        mask: Option<usize>,
    },
}

impl Material {
    /// `RenderType.format`.
    pub fn format(&self) -> VertexFormat {
        match self {
            Self::Fill
            | Self::Image(_)
            | Self::Glyphs { .. }
            | Self::Shader { .. }
            | Self::Layer { .. } => VertexFormat::Plain,
            Self::Tiled(_) => VertexFormat::Tiled,
            Self::Sdf => VertexFormat::Sdf,
        }
    }

    /// Its `TransparencyStateShard`.
    ///
    /// Java's custom shaders replace the alpha of what they are drawn on, and tiled sprites blend as
    /// whatever was drawn before them. In a layer the first cuts holes. Both are translucent here.
    pub fn blend(&self) -> Blend {
        match self {
            Self::Fill
            | Self::Image(_)
            | Self::Tiled(_)
            | Self::Glyphs { .. }
            | Self::Shader { .. } => Blend::Translucent,
            Self::Sdf | Self::Layer { .. } => Blend::Premultiplied,
        }
    }

    /// `UIRenderProfiler.renderTypeName`.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Image(_) => "image",
            Self::Tiled(_) => "tiled",
            Self::Sdf => "sdf",
            Self::Glyphs { .. } => "glyphs",
            Self::Shader { .. } => "shader",
            Self::Layer { .. } => "layer",
        }
    }
}

/// Something only the game can draw, for it takes a font or an item renderer.
#[derive(Clone, Debug, PartialEq)]
pub struct HostDraw {
    /// What.
    pub content: HostContent,
    /// Where its positions are.
    pub pose: Mat4,
    /// ARGB, with the tint applied.
    pub color: i32,
    /// See [`Batch::scissor`].
    pub scissor: Option<Rect>,
}

/// What a [`HostDraw`] draws.
#[derive(Clone, Debug, PartialEq)]
pub enum HostContent {
    /// `GuiGraphics.drawString` — one line, its corner up left at `position`.
    Text {
        /// The line.
        text: String,
        /// How it is written. Its colour is in [`HostDraw::color`].
        style: TextStyle,
        /// Where.
        position: Vec2,
        /// Whether it has a shadow.
        shadow: bool,
    },
    /// `DrawerHelper.drawItemStack`, 16 units wide before it is made to fit.
    Item {
        /// The stack.
        stack: ItemStack,
        /// Its corner up left.
        position: Vec2,
        /// How large to draw it.
        size: Vec2,
    },
    /// `DrawerHelper.drawFluidForGui`.
    Fluid {
        /// The stack, `{"id": …, "amount": …}`.
        stack: Value,
        /// Its corner up left.
        position: Vec2,
        /// How large to draw it.
        size: Vec2,
    },
}

impl HostContent {
    fn name(&self) -> &'static str {
        match self {
            Self::Text { .. } => "text",
            Self::Item { .. } => "item",
            Self::Fluid { .. } => "fluid",
        }
    }
}

/// One draw call.
#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
    /// The shader, and what it is given.
    pub material: Material,
    /// The pixels that may change, from the corner up left. `None` when nothing sticks out.
    pub scissor: Option<Rect>,
    /// Which of the buffer for the material's format the index 0 means.
    pub base_vertex: usize,
    /// How many vertices from there on are its own.
    pub vertex_count: usize,
    /// Which of [`DrawList::indices`], three to a triangle.
    pub indices: Range<usize>,
}

/// `RenderTarget` — what is drawn on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// The [`Surface`](super::Surface) of that name.
    Surface(String),
    /// An entry of [`DrawList::layers`]: a scratch image as large as the surface it is for.
    Layer(usize),
}

/// What to do next.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// `bindWrite` — draw on this from now on. A list begins on the surface it was made for.
    Target {
        /// What to draw on.
        target: Target,
        /// Whether to make all of it transparent first.
        clear: bool,
    },
    /// Draw some of the buffers.
    Draw(Batch),
    /// Draw something that is not in them.
    Host(HostDraw),
}

/// A frame, ready for a device.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawList {
    /// What to do, in order.
    pub steps: Vec<Step>,
    /// The vertices of each of [`VertexFormat::ALL`].
    pub buffers: [Vec<f32>; 3],
    /// The indices of all batches.
    pub indices: Vec<u16>,
    /// How large the scratch images have to be, in pixels.
    pub layers: Vec<Size>,
    /// What went into it.
    pub stats: FrameStats,
}

impl DrawList {
    /// The buffer for one format.
    pub fn vertices(&self, format: VertexFormat) -> &[f32] {
        &self.buffers[format as usize]
    }

    /// The draw calls among the steps.
    pub fn batches(&self) -> impl Iterator<Item = &Batch> {
        self.steps.iter().filter_map(|step| match step {
            Step::Draw(batch) => Some(batch),
            Step::Target { .. } | Step::Host(_) => None,
        })
    }
}

/// The counters of `UIRenderProfiler`, for one frame. See
/// [`RenderProfiler`](super::RenderProfiler) for which of Java's are left.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    /// `batches` — how many times the device is told to draw.
    pub draw_calls: usize,
    /// How many draws are left to the game.
    pub host_draws: usize,
    /// `batchFlushes` — how many times what had been collected was let go. Nothing moves across one.
    pub flushes: usize,
    /// How many times the target changes.
    pub target_switches: usize,
    /// `batchedCommands` by `renderTypeCounts`: the draws that were asked for, by
    /// [`Material::name`], and `text`, `item` and `fluid`.
    pub commands: BTreeMap<&'static str, usize>,
}

impl FrameStats {
    /// `batchedCommands` — how many draws were asked for and not dropped as invisible.
    pub fn command_count(&self) -> usize {
        self.commands.values().sum()
    }
}

// ---- the batcher ----

/// `UIDrawBatcher.Key` — draws with equal ones can become one.
#[derive(Clone, Debug, PartialEq)]
enum Key {
    Mesh(Material, Option<Rect>),
    /// Side by side the game can batch these itself.
    Text(Option<Rect>),
}

enum Content {
    Mesh(Mesh),
    Host(HostDraw),
}

struct Command {
    /// Which of [`DrawBatcher::keys`].
    key: usize,
    /// The pixels it can change, never none.
    bounds: Rect,
    content: Content,
}

/// `UIDrawBatcher` — collects draws, and lets go of them merged.
///
/// Bounds are in pixels of the target. They may be too large, which only means that less can be moved.
/// Where they are too small a draw can end up behind what it should cover. `None` is for not knowing,
/// and counts as everything.
pub struct DrawBatcher {
    viewport: Size,
    commands: Vec<Command>,
    /// `None` equals nothing, itself included.
    keys: Vec<Option<Key>>,
    /// Which of [`DrawList::layers`] are in use.
    taken: Vec<bool>,
    list: DrawList,
}

impl DrawBatcher {
    /// `beginFrame`, on a target of that size.
    pub fn new(viewport: Size) -> Self {
        Self {
            viewport,
            commands: Vec::new(),
            keys: Vec::new(),
            taken: Vec::new(),
            list: DrawList::default(),
        }
    }

    /// `tryRecord` — draws a mesh, with [`Mesh::transformed`] already applied. False when it is not of
    /// the material's format, or no proper mesh. One that nothing can be seen of is dropped.
    pub fn mesh(
        &mut self,
        material: Material,
        mesh: Mesh,
        bounds: Option<(Vec2, Vec2)>,
        scissor: Option<Rect>,
    ) -> bool {
        if mesh.format != material.format() || !mesh.is_valid() {
            return false;
        }
        if !mesh.indices.is_empty()
            && let Some((bounds, scissor)) = self.place(bounds, scissor)
        {
            let name = material.name();
            let key = self.key(Some(Key::Mesh(material, scissor)));
            self.record(name, key, bounds, Content::Mesh(mesh));
        }
        true
    }

    /// Hands a draw to the game. Its scissor is worked out here.
    pub fn host(&mut self, draw: HostDraw, bounds: Option<(Vec2, Vec2)>) {
        let Some((bounds, scissor)) = self.place(bounds, draw.scissor) else {
            return;
        };
        let is_text = matches!(draw.content, HostContent::Text { .. });
        let key = self.key(is_text.then_some(Key::Text(scissor)));
        let name = draw.content.name();
        let content = Content::Host(HostDraw { scissor, ..draw });
        self.record(name, key, bounds, content);
    }

    fn record(&mut self, name: &'static str, key: usize, bounds: Rect, content: Content) {
        *self.list.stats.commands.entry(name).or_default() += 1;
        self.commands.push(Command {
            key,
            bounds,
            content,
        });
    }

    // shortcut: a linear search, hash the keys once a UI shows thousands of different images at a time.
    fn key(&mut self, key: Option<Key>) -> usize {
        let known = key
            .as_ref()
            .and_then(|_| self.keys.iter().rposition(|other| *other == key));
        known.unwrap_or_else(|| {
            self.keys.push(key);
            self.keys.len() - 1
        })
    }

    /// `place` — the pixels a draw can change, and the scissor box if it is of any use. A draw that is
    /// inside it anyway goes without, and can share a draw call with those from elsewhere. `None` when
    /// it cannot be seen.
    fn place(
        &self,
        bounds: Option<(Vec2, Vec2)>,
        scissor: Option<Rect>,
    ) -> Option<(Rect, Option<Rect>)> {
        let viewport = Rect::of_absolute(0, 0, self.viewport.width, self.viewport.height);
        let is_known = |(min, max): &(Vec2, Vec2)| {
            let is_near = |corner: &Vec2| corner.abs().cmplt(Vec2::splat(BOUNDS_LIMIT)).all();
            is_near(min) && is_near(max) && min.cmple(*max).all()
        };
        let bounds = bounds.filter(is_known).map_or(viewport, |(min, max)| {
            let (min, max) = (min.floor().as_ivec2(), max.ceil().as_ivec2());
            viewport.intersects(Rect::of_absolute(min.x, min.y, max.x, max.y))
        });
        let (bounds, scissor) = match scissor {
            Some(scissor) if bounds.intersects(scissor) != bounds => {
                (bounds.intersects(scissor), Some(scissor))
            }
            _ => (bounds, None),
        };
        (bounds.left < bounds.right && bounds.up < bounds.down).then_some((bounds, scissor))
    }

    /// `UIVisualLayer.takeFromPool` — a scratch image of that size which is not in use. Clear it with
    /// [`Self::target`] before drawing on it.
    pub fn take_layer(&mut self, size: Size) -> usize {
        let mut slots = self.list.layers.iter().zip(&self.taken);
        let free = slots.position(|(own, is_taken)| *own == size && !is_taken);
        let layer = free.unwrap_or_else(|| {
            self.list.layers.push(size);
            self.taken.push(false);
            self.taken.len() - 1
        });
        self.taken[layer] = true;
        layer
    }

    /// `UIVisualLayer.release` — the next [`Self::take_layer`] may get it.
    pub fn release_layer(&mut self, layer: usize) {
        if let Some(is_taken) = self.taken.get_mut(layer) {
            *is_taken = false;
        }
    }

    /// Draws on something else from now on, `viewport` in size.
    pub fn target(&mut self, target: Target, viewport: Size, clear: bool) {
        self.flush();
        self.viewport = viewport;
        self.list.stats.target_switches += 1;
        self.list.steps.push(Step::Target { target, clear });
    }

    /// `barrier` — whatever is drawn after this comes after all that was drawn before.
    pub fn flush(&mut self) {
        if self.commands.is_empty() {
            return;
        }
        self.list.stats.flushes += 1;
        let keys = mem::take(&mut self.keys);
        let commands = mem::take(&mut self.commands);
        let draws: Vec<_> = commands
            .iter()
            .map(|draw| (draw.key, draw.bounds))
            .collect();
        let mut contents: Vec<_> = commands
            .into_iter()
            .map(|draw| Some(draw.content))
            .collect();
        for (key, run) in plan(&draws) {
            let run = run.into_iter().filter_map(|at| contents[at].take());
            let mut batch = None;
            for content in run {
                match (content, &keys[key]) {
                    (Content::Mesh(mesh), Some(Key::Mesh(material, scissor))) => {
                        let open = batch.take_if(|batch: &mut Batch| {
                            batch.vertex_count + mesh.vertex_count() > MAX_BATCH_VERTICES
                        });
                        self.draw(open);
                        let batch =
                            batch.get_or_insert_with(|| self.list.batch(material, *scissor));
                        self.list.append(batch, &mesh);
                    }
                    (Content::Host(draw), _) => {
                        self.list.stats.host_draws += 1;
                        self.list.steps.push(Step::Host(draw));
                    }
                    // A mesh is recorded with a key of its own kind.
                    (Content::Mesh(_), _) => {}
                }
            }
            self.draw(batch);
        }
    }

    fn draw(&mut self, batch: Option<Batch>) {
        if let Some(batch) = batch {
            self.list.stats.draw_calls += 1;
            self.list.steps.push(Step::Draw(batch));
        }
    }

    /// `endFrame`.
    pub fn finish(mut self) -> DrawList {
        self.flush();
        self.list
    }
}

impl DrawList {
    /// A batch at the end of the buffers, with nothing in it.
    fn batch(&self, material: &Material, scissor: Option<Rect>) -> Batch {
        let format = material.format();
        Batch {
            material: material.clone(),
            scissor,
            base_vertex: self.vertices(format).len() / format.stride(),
            vertex_count: 0,
            indices: self.indices.len()..self.indices.len(),
        }
    }

    /// Adds a mesh to the batch that is the last one.
    fn append(&mut self, batch: &mut Batch, mesh: &Mesh) {
        // Below `MAX_BATCH_VERTICES`, or `flush` would have started another.
        let first = batch.vertex_count as u16;
        self.indices
            .extend(mesh.indices.iter().map(|index| first + index));
        self.buffers[mesh.format as usize].extend_from_slice(&mesh.vertices);
        batch.vertex_count += mesh.vertex_count();
        batch.indices.end = self.indices.len();
    }
}

// ---- the planner ----

/// The least size of a cell of the grid, in pixels.
const MIN_CELL: i32 = 16;
/// How many cells there are at most along a side.
const MAX_CELLS: i32 = 64;
/// `BIG_CELLS` — a draw over more of them than this is asked about every time, and not put in each.
const LARGE: usize = 64;

/// `UIBatchPlanner.plan` — the order to draw in, as runs with the same key. Any two draws that overlap
/// stay in the order they are given.
///
/// Each gets the lowest layer that is not below any earlier draw it overlaps, and is above it if that
/// has another key. So those with different keys in one layer do not overlap, and a layer can be drawn
/// key by key. The first key of a layer is the last of the one before it, where they have one in common.
fn plan(draws: &[(usize, Rect)]) -> Vec<(usize, Vec<usize>)> {
    let mut layers: Vec<Vec<(usize, Vec<usize>)>> = Vec::new();
    for (at, layer) in assign_layers(draws).into_iter().enumerate() {
        layers.resize_with(layers.len().max(layer + 1), Vec::new);
        let key = draws[at].0;
        match layers[layer].iter_mut().find(|(other, _)| *other == key) {
            Some((_, members)) => members.push(at),
            None => layers[layer].push((key, vec![at])),
        }
    }
    let mut runs: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut layers = layers.into_iter().peekable();
    while let Some(mut groups) = layers.next() {
        let place_of = |groups: &[(usize, Vec<usize>)], key: usize| {
            groups.iter().position(|(other, _)| *other == key)
        };
        if let Some((key, run)) = runs.last_mut()
            && let Some(first) = place_of(&groups, *key)
        {
            run.extend(groups.remove(first).1);
        }
        let next = layers.peek().map_or(&[][..], Vec::as_slice);
        if let Some(last) = next.iter().find_map(|(key, _)| place_of(&groups, *key)) {
            let group = groups.remove(last);
            groups.push(group);
        }
        runs.extend(groups);
    }
    runs
}

/// `UIBatchPlanner.assignLayers`. The bounds must not be empty.
fn assign_layers(draws: &[(usize, Rect)]) -> Vec<usize> {
    let all = draws.iter().map(|(_, bounds)| *bounds);
    let Some(area) = all.reduce(|all, bounds| all.unions(bounds)) else {
        return Vec::new();
    };
    let cell = MIN_CELL.max(area.width().max(area.height()) / MAX_CELLS + 1);
    let columns = area.width() / cell + 1;
    let rows = area.height() / cell + 1;
    let mut grid: Vec<Vec<usize>> = vec![Vec::new(); (columns * rows) as usize];
    let mut large: Vec<usize> = Vec::new();
    // Which draw last asked about each, for one can be in several cells.
    let mut asked = vec![usize::MAX; draws.len()];
    let mut layers: Vec<usize> = Vec::with_capacity(draws.len());
    for (at, (key, bounds)) in draws.iter().enumerate() {
        let across = (bounds.left - area.left) / cell..=(bounds.right - 1 - area.left) / cell;
        let down = (bounds.up - area.up) / cell..=(bounds.down - 1 - area.up) / cell;
        let cells: Vec<usize> = down
            .flat_map(|row| {
                across
                    .clone()
                    .map(move |column| (row * columns + column) as usize)
            })
            .collect();
        let mut layer = 0;
        for &other in large
            .iter()
            .chain(cells.iter().flat_map(|cell| &grid[*cell]))
        {
            let (other_key, other_bounds) = draws[other];
            if mem::replace(&mut asked[other], at) != at && bounds.is_collide(other_bounds) {
                layer = layer.max(layers[other] + usize::from(other_key != *key));
            }
        }
        layers.push(layer);
        if cells.len() > LARGE {
            large.push(at);
        } else {
            cells.iter().for_each(|cell| grid[*cell].push(at));
        }
    }
    layers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::Rng;

    const WHITE: [f32; 4] = [1.0; 4];
    const VIEW: Size = Size::of(200, 100);

    /// A filled box, already where it goes.
    fn square(x: f32, y: f32, size: f32) -> Mesh {
        let mut mesh = Mesh::new(VertexFormat::Plain);
        mesh.quad(Quad::new(Vec2::new(x, y), Vec2::splat(size)), &WHITE);
        mesh
    }

    fn image(name: &str) -> Material {
        Material::Image(name.to_owned())
    }

    /// Draws a box with its bounds taken from its vertices.
    #[track_caller]
    fn draw(batcher: &mut DrawBatcher, material: Material, mesh: Mesh, scissor: Option<Rect>) {
        let bounds = Some(mesh.bounds());
        assert!(batcher.mesh(material, mesh, bounds, scissor));
    }

    fn materials(list: &DrawList) -> Vec<&Material> {
        list.batches().map(|batch| &batch.material).collect()
    }

    // ---- vertices ----

    #[test]
    fn strides_are_the_sums_of_the_attributes_java_registers() {
        assert_eq!(VertexFormat::ALL.map(VertexFormat::stride), [9, 14, 20]);
        for (at, format) in VertexFormat::ALL.into_iter().enumerate() {
            assert_eq!(format as usize, at, "buffers are indexed by it");
        }
    }

    #[test]
    fn a_quad_is_four_vertices_from_down_left_and_two_triangles() {
        let mut mesh = Mesh::new(VertexFormat::Plain);
        let quad = Quad {
            position: Vec2::new(10.0, 20.0),
            size: Vec2::new(4.0, 2.0),
            uv: [Vec2::new(0.25, 0.5), Vec2::new(0.75, 1.0)],
        };
        mesh.quad(quad, &[1.0, 0.5, 0.25, 0.125]);
        #[rustfmt::skip]
        assert_eq!(mesh.vertices, [
            10.0, 22.0, 0.0, 0.25, 1.0, 1.0, 0.5, 0.25, 0.125,
            14.0, 22.0, 0.0, 0.75, 1.0, 1.0, 0.5, 0.25, 0.125,
            14.0, 20.0, 0.0, 0.75, 0.5, 1.0, 0.5, 0.25, 0.125,
            10.0, 20.0, 0.0, 0.25, 0.5, 1.0, 0.5, 0.25, 0.125,
        ]);
        assert_eq!(mesh.indices, [0, 1, 2, 2, 3, 0]);
        assert_eq!(mesh.bounds(), (quad.position, Vec2::new(14.0, 22.0)));
    }

    #[test]
    fn what_a_vertex_is_not_given_is_zero_and_what_is_too_much_is_left_out() {
        let mut mesh = Mesh::new(VertexFormat::Tiled);
        mesh.vertex(Vec2::ONE, Vec2::ZERO, &[0.5]);
        mesh.vertex(Vec2::ONE, Vec2::ZERO, &[0.5; 30]);
        assert_eq!(mesh.vertices.len(), 28);
        assert_eq!(
            mesh.vertices[5..14],
            [0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        );
        assert_eq!(mesh.vertices[19..28], [0.5; 9]);
    }

    #[test]
    fn a_pose_moves_positions_and_a_tint_reaches_both_colours_and_nothing_else() {
        let mut mesh = Mesh::new(VertexFormat::Sdf);
        mesh.vertex(Vec2::new(1.0, 2.0), Vec2::new(3.0, 4.0), &[1.0; 15]);
        let pose =
            Mat4::from_translation(Vec3::new(10.0, 0.0, 7.0)) * Mat4::from_scale(Vec3::splat(2.0));
        let mesh = mesh.transformed(&pose, Vec4::new(0.5, 1.0, 0.0, 0.25));
        #[rustfmt::skip]
        assert_eq!(mesh.vertices, [
            12.0, 4.0, 7.0,
            3.0, 4.0,
            0.5, 1.0, 0.0, 0.25,
            0.5, 1.0, 0.0, 0.25,
            1.0, 1.0, 1.0, 1.0,
            1.0, 1.0, 1.0,
        ]);
    }

    #[test]
    fn a_box_with_equal_corners_reaches_half_a_pixel_past_its_shape() {
        let (center, half) = (Vec2::new(50.0, 20.0), Vec2::new(10.0, 5.0));
        // At one pixel to the unit the blur is wider than the margin of the quad, which ends it.
        let (min, max) = sdf_bounds(&Mat4::IDENTITY, center, half, 1.0).unwrap();
        assert_eq!((min, max), (Vec2::new(38.5, 13.5), Vec2::new(61.5, 26.5)));
        // At four it is a quarter of a unit on each side: one pixel, and the slack.
        let (min, max) = sdf_bounds(&Mat4::IDENTITY, center, half, 4.0).unwrap();
        assert!(min.abs_diff_eq(Vec2::new(158.5, 58.5), 0.01), "{min}");
        assert!(max.abs_diff_eq(Vec2::new(241.5, 101.5), 0.01), "{max}");
        // A quarter turn swaps the sides.
        let turned = Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let (min, max) = sdf_bounds(&turned, Vec2::ZERO, half, 4.0).unwrap();
        assert!((max - min).abs_diff_eq(Vec2::new(43.0, 83.0), 0.01));
        let flat = Mat4::from_scale(Vec3::new(1.0, 0.0, 1.0));
        assert_eq!(sdf_bounds(&flat, center, half, 1.0), None);
    }

    // ---- the batcher ----

    #[test]
    fn two_of_a_kind_become_one_draw_call_over_both_their_vertices() {
        let mut batcher = DrawBatcher::new(VIEW);
        draw(&mut batcher, Material::Fill, square(0.0, 0.0, 10.0), None);
        draw(&mut batcher, Material::Fill, square(20.0, 0.0, 10.0), None);
        let list = batcher.finish();
        let batch = Batch {
            material: Material::Fill,
            scissor: None,
            base_vertex: 0,
            vertex_count: 8,
            indices: 0..12,
        };
        assert_eq!(list.steps, [Step::Draw(batch)]);
        assert_eq!(list.indices, [0, 1, 2, 2, 3, 0, 4, 5, 6, 6, 7, 4]);
        let vertices = list.vertices(VertexFormat::Plain);
        assert_eq!(vertices[..36], square(0.0, 0.0, 10.0).vertices);
        assert_eq!(vertices[36..], square(20.0, 0.0, 10.0).vertices);
        assert_eq!(list.stats.command_count(), 2);
    }

    #[test]
    fn draws_change_places_only_where_they_do_not_overlap() {
        let run = |second: f32| {
            let mut batcher = DrawBatcher::new(VIEW);
            draw(&mut batcher, Material::Fill, square(0.0, 0.0, 10.0), None);
            draw(&mut batcher, image("a"), square(0.0, 0.0, 10.0), None);
            draw(
                &mut batcher,
                Material::Fill,
                square(second, 0.0, 10.0),
                None,
            );
            batcher.finish()
        };
        let (fill, a) = (Material::Fill, image("a"));
        assert_eq!(materials(&run(10.0)), [&fill, &a]);
        assert_eq!(materials(&run(9.0)), [&fill, &a, &fill]);
    }

    #[test]
    fn a_base_vertex_counts_in_the_buffer_of_its_own_format() {
        let mut tile = Mesh::new(VertexFormat::Tiled);
        tile.quad(Quad::new(Vec2::ZERO, Vec2::ONE), &WHITE);
        let mut batcher = DrawBatcher::new(VIEW);
        draw(&mut batcher, Material::Fill, square(0.0, 0.0, 1.0), None);
        draw(&mut batcher, Material::Tiled("a".into()), tile, None);
        draw(&mut batcher, image("a"), square(0.0, 0.0, 1.0), None);
        let list = batcher.finish();
        let places: Vec<_> = list
            .batches()
            .map(|batch| (batch.base_vertex, batch.indices.clone()))
            .collect();
        assert_eq!(places, [(0, 0..6), (0, 6..12), (4, 12..18)]);
        assert_eq!(list.vertices(VertexFormat::Tiled).len(), 4 * 14);
        assert!(list.vertices(VertexFormat::Sdf).is_empty());
    }

    #[test]
    fn a_scissor_that_cuts_nothing_off_does_not_keep_draws_apart() {
        let left = Rect::of_absolute(0, 0, 50, 50);
        let right = Rect::of_absolute(50, 0, 100, 50);
        let mut batcher = DrawBatcher::new(VIEW);
        draw(
            &mut batcher,
            Material::Fill,
            square(0.0, 0.0, 10.0),
            Some(left),
        );
        draw(
            &mut batcher,
            Material::Fill,
            square(60.0, 0.0, 10.0),
            Some(right),
        );
        // Sticks out.
        draw(
            &mut batcher,
            Material::Fill,
            square(95.0, 0.0, 10.0),
            Some(right),
        );
        let list = batcher.finish();
        let cuts: Vec<_> = list
            .batches()
            .map(|batch| (batch.scissor, batch.vertex_count))
            .collect();
        assert_eq!(cuts, [(None, 8), (Some(right), 4)]);
    }

    #[test]
    fn what_cannot_be_seen_is_dropped() {
        let mut batcher = DrawBatcher::new(VIEW);
        let elsewhere = Rect::of_absolute(50, 50, 60, 60);
        // Two scissors that miss each other leave a reversed one.
        let reversed = elsewhere.intersects(Rect::of_absolute(0, 0, 10, 10));
        for scissor in [elsewhere, reversed, Rect::ZERO] {
            draw(
                &mut batcher,
                Material::Fill,
                square(0.0, 0.0, 10.0),
                Some(scissor),
            );
        }
        draw(&mut batcher, Material::Fill, square(200.0, 0.0, 10.0), None);
        draw(&mut batcher, Material::Fill, square(-10.0, 0.0, 10.0), None);
        draw(&mut batcher, Material::Fill, square(5.0, 5.0, 0.0), None);
        draw(
            &mut batcher,
            Material::Fill,
            Mesh::new(VertexFormat::Plain),
            None,
        );
        assert_eq!(batcher.finish(), DrawList::default());
    }

    #[test]
    fn a_draw_of_unknown_extent_covers_everything() {
        for bounds in [
            None,
            Some((Vec2::NAN, Vec2::NAN)),
            Some((Vec2::ZERO, Vec2::splat(1e9))),
            Some((Vec2::ONE, Vec2::ZERO)),
        ] {
            let mut batcher = DrawBatcher::new(VIEW);
            draw(&mut batcher, Material::Fill, square(0.0, 0.0, 10.0), None);
            assert!(batcher.mesh(image("a"), square(50.0, 0.0, 10.0), bounds, None));
            draw(&mut batcher, Material::Fill, square(100.0, 0.0, 10.0), None);
            assert_eq!(batcher.finish().stats.draw_calls, 3, "{bounds:?}");
        }
    }

    #[test]
    fn a_mesh_that_is_none_is_refused() {
        let mut batcher = DrawBatcher::new(VIEW);
        let mut refuse = |material: Material, mesh: Mesh| {
            let bounds = Some(mesh.bounds());
            assert!(!batcher.mesh(material, mesh, bounds, None));
        };
        refuse(Material::Sdf, square(0.0, 0.0, 1.0));
        refuse(Material::Fill, square(f32::NAN, 0.0, 1.0));
        let mut dangling = square(0.0, 0.0, 1.0);
        dangling.triangle([0, 1, 4]);
        refuse(Material::Fill, dangling);
        let mut partial = square(0.0, 0.0, 1.0);
        partial.indices.pop();
        refuse(Material::Fill, partial);
        let mut huge = Mesh::new(VertexFormat::Plain);
        for _ in 0..=MAX_BATCH_VERTICES / 4 {
            huge.quad(Quad::new(Vec2::ZERO, Vec2::ONE), &WHITE);
        }
        refuse(Material::Fill, huge);
        assert_eq!(batcher.finish(), DrawList::default());
    }

    #[test]
    fn past_its_capacity_a_batch_goes_on_as_another() {
        const DRAWS: usize = MAX_BATCH_VERTICES / 4 + 10;
        let mut batcher = DrawBatcher::new(VIEW);
        for at in 0..DRAWS {
            draw(
                &mut batcher,
                Material::Fill,
                square((at % 100) as f32, 0.0, 1.0),
                None,
            );
        }
        let list = batcher.finish();
        let shape: Vec<_> = list
            .batches()
            .map(|batch| (batch.base_vertex, batch.vertex_count, batch.indices.clone()))
            .collect();
        let full = MAX_BATCH_VERTICES / 4 * 6;
        assert_eq!(shape, [(0, 65536, 0..full), (65536, 40, full..full + 60)]);
        assert_eq!(list.indices[full - 2], u16::MAX);
        assert_eq!(list.indices[full..full + 6], [0, 1, 2, 2, 3, 0]);
        assert_eq!(list.vertices(VertexFormat::Plain).len(), DRAWS * 4 * 9);
        assert_eq!(
            (list.stats.command_count(), list.stats.draw_calls),
            (DRAWS, 2)
        );
    }

    #[test]
    fn nothing_moves_across_a_flush() {
        let mut batcher = DrawBatcher::new(VIEW);
        batcher.flush();
        draw(&mut batcher, Material::Fill, square(0.0, 0.0, 10.0), None);
        batcher.flush();
        draw(&mut batcher, Material::Fill, square(50.0, 0.0, 10.0), None);
        let stats = batcher.finish().stats;
        assert_eq!((stats.draw_calls, stats.flushes), (2, 2));
    }

    #[test]
    fn lines_of_text_gather_and_items_stay_where_they_are() {
        let text = |text: &str| HostContent::Text {
            text: text.to_owned(),
            style: TextStyle::default(),
            position: Vec2::ZERO,
            shadow: false,
        };
        let item = HostContent::Item {
            stack: ItemStack::of("minecraft:stone", 1),
            position: Vec2::ZERO,
            size: Vec2::splat(16.0),
        };
        let at = |x: f32| Some((Vec2::new(x, 0.0), Vec2::new(x + 10.0, 10.0)));
        let host = |content: HostContent| HostDraw {
            content,
            pose: Mat4::IDENTITY,
            color: -1,
            scissor: None,
        };
        let mut batcher = DrawBatcher::new(VIEW);
        for (row, name) in ["a", "b"].into_iter().enumerate() {
            let x = 20.0 * row as f32;
            draw(&mut batcher, Material::Fill, square(x, 0.0, 10.0), None);
            batcher.host(host(text(name)), at(x));
        }
        batcher.host(host(item.clone()), None);
        batcher.host(host(item.clone()), None);
        batcher.host(host(text("gone")), at(500.0));
        let list = batcher.finish();
        let [Step::Draw(fill), rest @ ..] = &list.steps[..] else {
            panic!("{:?}", list.steps);
        };
        assert_eq!(fill.vertex_count, 8);
        let expected =
            [text("a"), text("b"), item.clone(), item].map(|draw| Step::Host(host(draw)));
        assert_eq!(rest, expected);
        let counted = [("fill", 2), ("item", 2), ("text", 2)];
        assert_eq!(list.stats.commands, BTreeMap::from(counted));
    }

    #[test]
    fn a_layer_is_used_again_once_released_and_only_at_its_size() {
        let mut batcher = DrawBatcher::new(VIEW);
        assert_eq!(batcher.take_layer(VIEW), 0);
        assert_eq!(batcher.take_layer(VIEW), 1);
        batcher.release_layer(0);
        assert_eq!(batcher.take_layer(Size::of(10, 10)), 2);
        assert_eq!(batcher.take_layer(VIEW), 0);
        batcher.release_layer(99);
        assert_eq!(batcher.finish().layers, [VIEW, VIEW, Size::of(10, 10)]);
    }

    // ---- the planner ----

    #[test]
    fn a_layer_starts_with_the_key_the_last_one_ended_on() {
        let at = |x: i32| Rect::of_absolute(x, 0, x + 10, 10);
        // Rows of a background and an icon over it, and one icon more.
        let draws = [
            (0, at(0)),
            (1, at(0)),
            (0, at(20)),
            (1, at(20)),
            (1, at(40)),
        ];
        // The lone icon is in the layer of the backgrounds, and is moved to its end.
        assert_eq!(plan(&draws), [(0, vec![0, 2]), (1, vec![4, 1, 3])]);
        assert_eq!(plan(&[]), []);
    }

    #[test]
    fn a_target_of_any_size_can_be_planned_for() {
        let all = Rect::of_absolute(0, 0, i32::MAX, i32::MAX);
        let corner = Rect::of_absolute(i32::MAX - 1, i32::MAX - 1, i32::MAX, i32::MAX);
        assert_eq!(
            assign_layers(&[(0, all), (1, corner), (0, corner)]),
            [0, 1, 2]
        );
    }

    /// The promise the whole module rests on, against the pairs one by one.
    #[test]
    fn overlapping_draws_keep_their_order_and_none_is_lost() {
        let mut rng = Rng::from_seed(7);
        let mut merged = 0;
        for round in 0..300 {
            let extent = [40, 300, 5000][round % 3];
            let draws: Vec<_> = (0..rng.next_usize_below(80))
                .map(|_| {
                    let mut below = |bound| rng.next_i32_below(bound);
                    let (left, up) = (below(extent), below(extent));
                    let (width, height) = (1 + below(extent / 2), 1 + below(extent / 4));
                    let bounds = Rect::of_relative(left, up, width, height);
                    (below(4) as usize, bounds)
                })
                .collect();
            let runs = plan(&draws);
            merged += draws.len() - runs.len();
            for (key, run) in &runs {
                assert!(run.iter().all(|at| draws[*at].0 == *key));
            }
            for pair in runs.windows(2) {
                assert_ne!(pair[0].0, pair[1].0, "neighbours should be one run");
            }
            let order: Vec<_> = runs.into_iter().flat_map(|(_, run)| run).collect();
            let mut sorted = order.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..draws.len()).collect::<Vec<_>>());
            for (place, later) in order.iter().enumerate() {
                for earlier in &order[..place] {
                    let overlap = draws[*earlier].1.is_collide(draws[*later].1);
                    assert!(!overlap || earlier < later, "round {round}");
                }
            }
        }
        assert!(merged > 1000, "only {merged} draws were merged");
    }
}
