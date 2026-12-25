//! `gui.texture` — the pictures a UI is made of, and the shapes they are drawn as.
//!
//! # What a texture is without a device
//!
//! Two things, and Java's `IGuiTexture` was both at once:
//!
//! - **A description**, which a stylesheet can name, compare, fade into another and write back. That is
//!   [`Texture`], an enum of kinds with a colour and a transform. It has been there since the style
//!   engine, and is data through and through.
//! - **Something that can be drawn.** That is [`GuiTexture`], a trait of one method: given a
//!   [`GuiContext`] and a box, draw on the box. What comes of it are triangles and a
//!   [`Material`], and no device is involved.
//!
//! The second is a trait because the list is open. A mod adds its own by implementing it, `mod-ldlib2`
//! first of all; a closure is one already, as `IGuiTexture` was a functional interface. [`Texture`]
//! implements it, and so do the three kinds a stylesheet has no words for: [`AnimationTexture`],
//! [`TextTexture`] and [`StackTexture`].
//!
//! # What each class became
//!
//! | Java | Rust |
//! |---|---|
//! | `IGuiTexture`, `IGuiRenderable` | [`GuiTexture`] |
//! | `EmptyTexture`, `ColorRectTexture`, `ColorBorderTexture`, `RectTexture`, `SDFRectTexture`, `SpriteTexture`, `VanillaSpriteTexture`, `ShaderTexture`, `GuiTextureGroup`, `UIResourceTexture` | the [`TextureShape`]s, drawn here |
//! | `TransformTexture` | [`Texture::transform`], and a field of the other three |
//! | `MissingTexture` | [`MISSING_IMAGE`], drawn for whatever the host does not have |
//! | `DynamicTexture` | a closure: <code>\|context, at, size\| texture.get().draw(context, at, size)</code> |
//! | `AnimationTexture`, `TextTexture` | the same |
//! | `ItemStackTexture`, `FluidStackTexture` | [`StackTexture`]. They differ in one call |
//! | `ITextureSize` | [`GuiHost::image_size`](crate::gui::ui::rendering::GuiHost::image_size), and [`AssetImages`] to answer it |
//! | `Icons` | [`Icons`] and [`FileIcons`] |
//!
//! `copy` is `Clone`. `setColor`, `rotate`, `scale` and the like are fields. `interpolate` is
//! [`Texture::interpolate`], which only styles ever call.
//!
//! # Judgement calls
//!
//! - **A shader is named, not carried.** [`TextureShape::Shader`] has the location, and
//!   [`Material::Shader`] adds the two uniforms it is given. The source is a file that a resource pack
//!   can replace and an editor reloads, so a copy in every style that mentions it would be large and
//!   soon wrong. Whoever compiles it opens it with [`AssetFiles::find`]. The rounded box needs no name
//!   at all: its shader is one of the renderer's own, [`Material::Sdf`].
//! - **The icons stay data.** [`Icons`] has every name Java has, checked against its assets, because
//!   stylesheets and widgets refer to them by name. Only the icons for kinds of files can be added to,
//!   and [`FileIcons`] is a value for that and not a global.
//! - **An animation goes by the game's clock.** Java counts ticks in the texture, which drawing then
//!   changes. [`AnimationTexture::frame_at`] is a function of the tick, so two of the same are in step
//!   and one that was hidden has gone on. [`KeyFrames`] have the frames; the engine that plays them is
//!   for what ends, and this does not.
//! - **Repeating is left to the shader.** Vanilla sprites are tiled in Java with a quad for each tile,
//!   which takes forever where the tile is a pixel and the element large. One quad of
//!   [`Material::Tiled`] is the same picture, but for one line of Java's shader, which that explains.
//!
//! # What was dropped
//!
//! - The editor's half: `createPreview`, the drawings of cells and borders over the whole image, the
//!   dialogs that pick a file, and the search for sprites. They are built from elements. What the
//!   dialogs do with the file is [`texture_location`] and [`shader_location`].
//! - The configured uniforms of a `ShaderTexture`. They belong to `LDShaderHolder`, which holds a
//!   compiled shader.
//! - `IGuiTexture.CODEC` finds a class by its registered name. A [`Texture`] is saved as its LSS text,
//!   and the other three implement serde; whoever holds one knows which. The `Supplier` of a
//!   `TextTexture` is a closure that makes one.
//! - Localisation. `new TextTexture(key)` looks its argument up and formats it, which goes wrong for
//!   anything with a percent sign in it. [`TextTexture::new`] is Java's `raw`; look a key up with
//!   [`Localization`](crate::utils::text::Localization) first.
//!
//! # Deviations
//!
//! - A box without a width or a height draws nothing, except text, which may be larger than its box.
//!   Java mostly agrees.
//! - A corner is at most [`MAX_CORNER_SEGMENTS`] pieces, and at least one. A stylesheet can ask for two
//!   thousand million. The outline of a rounded box is no wider than half the box, as that of a square
//!   one already was. Radii and outlines are not negative.
//! - A resource inside of itself is the missing texture at any distance, and not only when it is
//!   directly itself. So is one at the end of too long a chain, or past too many of them.
//!
//! Kept, though odd: the first radius of `rect(…)` is the corner up left, and of `sdf(…)` the one down
//! left. The one is tessellated and the other picked in Java's shader, which counts from there.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::f32::consts::FRAC_PI_2;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use glam::{Vec2, Vec4};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::ui::rendering::GuiContext;
use super::ui::rendering::batch::{
    HostContent, Material, Mesh, Quad, SDF_MARGIN, VertexFormat, sdf_bounds,
};
use super::ui::style::values::{
    MAX_NESTING, RectShape, Texture, TextureShape, Transform2D, WrapMode, identifier,
};
use crate::math::{Rect, Size};
use crate::utils::ColorUtils;
use crate::utils::animation::KeyFrames;
use crate::utils::assets::AssetFiles;
use crate::utils::data::ItemStack;
use crate::utils::files::FileUtility;

/// `MissingTextureAtlasSprite` — the image drawn in place of one there is none of. The host has to have
/// it.
pub const MISSING_IMAGE: &str = "minecraft:missingno";

/// The most pieces a rounded corner is made of. Past this they are smaller than pixels.
pub const MAX_CORNER_SEGMENTS: i32 = 256;

/// How many textures may be inside of each other, through groups and resources together. A stylesheet can
/// write half as many by itself.
const MAX_DEPTH: usize = 2 * MAX_NESTING;

/// How many resources one texture may be made of. Those that name two others each double at every step.
const MAX_RESOURCES: usize = 1_000;

/// How many ticks each stack of a [`StackTexture`] is shown for.
const TICKS_PER_STACK: u64 = 20;

/// `IGuiTexture` — something to draw on a box.
pub trait GuiTexture {
    /// `draw` — draws on the box at `position` of this `size`, where the context's pose has it.
    fn draw(&self, context: &mut GuiContext<'_>, position: Vec2, size: Vec2);
}

/// `IGuiTexture` as a lambda, `IGuiRenderable` and `DynamicTexture`.
impl<F: Fn(&mut GuiContext<'_>, Vec2, Vec2)> GuiTexture for F {
    fn draw(&self, context: &mut GuiContext<'_>, position: Vec2, size: Vec2) {
        self(context, position, size);
    }
}

impl GuiTexture for Texture {
    fn draw(&self, context: &mut GuiContext<'_>, position: Vec2, size: Vec2) {
        if has_no_area(size) {
            return;
        }
        if context.nesting.depth == 0 {
            context.nesting.resolved = 0;
        }
        let color = self.color.unwrap_or(-1);
        transformed(
            context,
            &self.transform,
            position,
            size,
            |context| match &self.shape {
                TextureShape::Empty => {}
                TextureShape::Fill => fill(context, &[(position, size)], color),
                TextureShape::Border(width) => border(context, position, size, *width, color),
                TextureShape::Rect(shape) => rect(context, position, size, shape, color),
                TextureShape::Sdf(shape) => sdf(context, position, size, shape, color),
                TextureShape::Sprite {
                    location,
                    region,
                    border,
                } => {
                    let sprite = Sprite {
                        location,
                        region: *region,
                        border: *border,
                        color,
                        wrap: self.wrap.unwrap_or_default(),
                    };
                    sprite.draw(context, position, size);
                }
                TextureShape::Icon { namespace, name } => {
                    let sprite = Sprite {
                        location: &icon_location(namespace, name),
                        region: None,
                        border: [0; 4],
                        color,
                        wrap: self.wrap.unwrap_or_default(),
                    };
                    sprite.draw(context, position, size);
                }
                TextureShape::Shader(location) => shader(context, position, size, location, color),
                TextureShape::VanillaSprite(location) => {
                    atlas_sprite(context, position, size, location, color);
                }
                TextureShape::Group(members) => {
                    for member in members {
                        nested(context, member, position, size);
                    }
                }
                TextureShape::Resource { provider, path } => {
                    resource(context, position, size, self, provider, path);
                }
            },
        );
    }
}

/// How far a texture has been followed into what it is made of. The files that say so are anyone's.
#[derive(Default)]
pub(crate) struct Nesting {
    /// The resources being drawn, each inside the one before.
    resources: Vec<(String, String)>,
    /// How many textures are being drawn, each inside the one before.
    depth: usize,
    /// How many resources the outermost of them has taken so far.
    resolved: usize,
}

/// Draws a texture that is part of another one.
fn nested(context: &mut GuiContext<'_>, texture: &Texture, at: Vec2, size: Vec2) {
    if context.nesting.depth >= MAX_DEPTH {
        return missing(context, at, size);
    }
    context.nesting.depth += 1;
    texture.draw(context, at, size);
    context.nesting.depth -= 1;
}

/// `UIResourceTexture.getInternalTexture().draw` — what a provider has at `path`, in the colour and with
/// the wrapping that `reference` asks for.
fn resource(
    context: &mut GuiContext<'_>,
    at: Vec2,
    size: Vec2,
    reference: &Texture,
    provider: &str,
    path: &str,
) {
    let name = (provider.to_owned(), path.to_owned());
    let nesting = &mut context.nesting;
    nesting.resolved += 1;
    let is_allowed = nesting.resolved <= MAX_RESOURCES && !nesting.resources.contains(&name);
    let found = is_allowed
        .then(|| context.host.resource(provider, path))
        .flatten();
    let Some(mut found) = found else {
        return missing(context, at, size);
    };
    if let Some(color) = reference.color {
        found.recolor(&|_| color);
    }
    found.wrap = reference.wrap.or(found.wrap);
    context.nesting.resources.push(name);
    nested(context, &found, at, size);
    context.nesting.resources.pop();
}

/// Whether there is nothing to draw on. A size that is not a number is none either.
fn has_no_area(size: Vec2) -> bool {
    !size.cmpgt(Vec2::ZERO).all()
}

/// `TransformTexture.draw` — `preDraw` and `postDraw` around what a texture draws.
fn transformed<'a>(
    context: &mut GuiContext<'a>,
    transform: &Transform2D,
    position: Vec2,
    size: Vec2,
    draw: impl FnOnce(&mut GuiContext<'a>),
) {
    context.pose_stack().push();
    if !transform.is_identity() {
        context.pose_stack().mul(transform.matrix(position, size));
    }
    draw(context);
    context.pose_stack().pop();
}

// ---- shapes ----

/// `DrawerHelper.drawSolidRect`, for any number of boxes in one colour. Those without an area are left
/// out.
fn fill(context: &mut GuiContext<'_>, boxes: &[(Vec2, Vec2)], color: i32) {
    let mut mesh = Mesh::new(VertexFormat::Plain);
    add_boxes(&mut mesh, boxes, color);
    context.draw_mesh(Material::Fill, mesh);
}

fn add_boxes(mesh: &mut Mesh, boxes: &[(Vec2, Vec2)], color: i32) {
    let color = ColorUtils::to_vec4(color).to_array();
    for (position, size) in boxes.iter().filter(|(_, size)| !has_no_area(*size)) {
        let uv = [Vec2::ZERO; 2];
        let (position, size) = (*position, *size);
        mesh.quad(Quad { position, size, uv }, &color);
    }
}

/// `MissingTexture.draw`.
fn missing(context: &mut GuiContext<'_>, position: Vec2, size: Vec2) {
    let quad = Quad::new(position, size);
    image(context, MISSING_IMAGE, quad, -1);
}

/// One quad of an image.
fn image(context: &mut GuiContext<'_>, location: &str, quad: Quad, color: i32) {
    let mut mesh = Mesh::new(VertexFormat::Plain);
    mesh.quad(quad, &ColorUtils::to_vec4(color).to_array());
    context.draw_mesh(Material::Image(location.to_owned()), mesh);
}

/// `ColorBorderTexture.drawInternal` — around the box, or within it when `width` is negative.
fn border(context: &mut GuiContext<'_>, at: Vec2, size: Vec2, width: i32, color: i32) {
    let line = width.unsigned_abs() as f32;
    let box_at =
        |x: f32, y: f32, width: f32, height: f32| (at + Vec2::new(x, y), Vec2::new(width, height));
    let boxes = if width >= 0 {
        [
            box_at(-line, size.y, size.x + 2.0 * line, line),
            box_at(-line, 0.0, line, size.y),
            box_at(size.x, 0.0, line, size.y),
            box_at(-line, -line, size.x + 2.0 * line, line),
        ]
    } else {
        [
            box_at(0.0, 0.0, size.x - line, line),
            box_at(0.0, line, line, size.y - line),
            box_at(line, size.y - line, size.x - line, line),
            box_at(size.x - line, 0.0, line, size.y - line),
        ]
    };
    fill(context, &boxes, color);
}

/// `RectTexture.drawInternal` — a box with round corners, cut into triangles.
fn rect(context: &mut GuiContext<'_>, at: Vec2, size: Vec2, shape: &RectShape, color: i32) {
    let most = size.min_element() * 0.5;
    let within = |length: f32| length.min(most).max(0.0);
    let radii = shape.radius.to_array().map(within);
    let stroke = within(shape.stroke);
    let has_fill = ColorUtils::alpha_i(color) > 0;
    let has_stroke = stroke > 0.0 && ColorUtils::alpha_i(shape.border_color) > 0;

    let mut mesh = Mesh::new(VertexFormat::Plain);
    if radii == [0.0; 4] {
        if has_fill {
            add_boxes(&mut mesh, &[(at, size)], color);
        }
        if has_stroke {
            let side = Vec2::new(stroke, size.y - stroke * 2.0);
            let boxes = [
                (at, Vec2::new(size.x, stroke)),
                (
                    at + Vec2::new(0.0, size.y - stroke),
                    Vec2::new(size.x, stroke),
                ),
                (at + Vec2::new(0.0, stroke), side),
                (at + Vec2::new(size.x - stroke, stroke), side),
            ];
            add_boxes(&mut mesh, &boxes, shape.border_color);
        }
    } else {
        let segments = shape.corner_segments.clamp(1, MAX_CORNER_SEGMENTS) as usize;
        let outer = outline(at, size, radii, segments);
        if has_fill {
            add_fan(&mut mesh, at + size * 0.5, &outer, color);
        }
        if has_stroke {
            let inner = radii.map(|radius| (radius - stroke).max(0.0));
            let inner = outline(at + stroke, size - stroke * 2.0, inner, segments);
            add_ring(&mut mesh, &outer, &inner, shape.border_color);
        }
    }
    context.draw_mesh(Material::Fill, mesh);
}

/// `appendCorner` for each corner, clockwise from the one up left.
fn outline(at: Vec2, size: Vec2, radii: [f32; 4], segments: usize) -> Vec<Vec2> {
    let corners = [Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y];
    let arc = |(corner, radius): (usize, f32)| {
        let place = corners[corner];
        let center = at + size * place + radius * (Vec2::ONE - 2.0 * place);
        (0..=segments).map(move |step| {
            let quarter = ((corner + 2) % 4) as f32 + step as f32 / segments as f32;
            center + radius * Vec2::from_angle(quarter * FRAC_PI_2)
        })
    };
    radii.into_iter().enumerate().flat_map(arc).collect()
}

/// `drawFill`.
fn add_fan(mesh: &mut Mesh, center: Vec2, outline: &[Vec2], color: i32) {
    let color = ColorUtils::to_vec4(color).to_array();
    let center = mesh.vertex(center, Vec2::ZERO, &color);
    let edge = add_vertices(mesh, outline, &color);
    for (at, vertex) in edge.iter().enumerate() {
        mesh.triangle([edge[(at + 1) % edge.len()], *vertex, center]);
    }
}

/// `drawBorder`. Both outlines have as many points.
fn add_ring(mesh: &mut Mesh, outer: &[Vec2], inner: &[Vec2], color: i32) {
    let color = ColorUtils::to_vec4(color).to_array();
    let outer = add_vertices(mesh, outer, &color);
    let inner = add_vertices(mesh, inner, &color);
    for at in 0..outer.len().min(inner.len()) {
        let next = (at + 1) % outer.len();
        mesh.triangle([outer[at], inner[at], outer[next]]);
        mesh.triangle([outer[next], inner[at], inner[next]]);
    }
}

fn add_vertices(mesh: &mut Mesh, points: &[Vec2], color: &[f32]) -> Vec<u16> {
    let add = |point: &Vec2| mesh.vertex(*point, Vec2::ZERO, color);
    points.iter().map(add).collect()
}

/// `SDFRectTexture.drawInternal` — a box with round corners, which the shader works out from the
/// distance to its edge.
fn sdf(context: &mut GuiContext<'_>, at: Vec2, size: Vec2, shape: &RectShape, color: i32) {
    let half = size * 0.5;
    let center = at + half;
    let reach = half + SDF_MARGIN;
    let quad = Quad {
        position: center - reach,
        size: reach * 2.0,
        uv: [-reach, reach],
    };
    let colors = [color, shape.border_color].map(|color| ColorUtils::to_vec4(color).to_array());
    // With a negative outline the inside is larger than the box, and larger than `sdf_bounds` says.
    let radius = shape.radius.max(Vec4::ZERO).to_array();
    let form = [half.x, half.y, shape.stroke.max(0.0)];
    let rest = [&colors[0][..], &colors[1], &radius, &form].concat();
    let mut mesh = Mesh::new(VertexFormat::Sdf);
    mesh.quad(quad, &rest);
    let is_even = radius.iter().all(|other| *other == radius[0]);
    context.record(Material::Sdf, mesh, |context, quad| {
        let scale = context.surface().gui_scale;
        let tight = is_even.then(|| sdf_bounds(&context.pose(), center, half, scale));
        tight.flatten().or(quad)
    });
}

/// `ShaderTexture.drawInternal`. The image is upside down to it, as in Java. What the shader does with
/// the vertices is its own business, so nothing moves across it.
fn shader(context: &mut GuiContext<'_>, at: Vec2, size: Vec2, location: &str, color: i32) {
    let material = Material::Shader {
        location: location.to_owned(),
        rect: Vec4::new(at.x, at.y, size.x, size.y),
        mouse: context.local_mouse().unwrap_or(Vec2::splat(f32::MIN)),
    };
    let quad = Quad {
        position: at,
        size,
        uv: [Vec2::Y, Vec2::X],
    };
    let mut mesh = Mesh::new(VertexFormat::Plain);
    mesh.quad(quad, &ColorUtils::to_vec4(color).to_array());
    context.record(material, mesh, |_, _| None);
}

// ---- sprites ----

/// `SpriteTexture` — part of an image, whose border keeps its size.
struct Sprite<'s> {
    location: &'s str,
    region: Option<Rect>,
    border: [i32; 4],
    color: i32,
    wrap: WrapMode,
}

impl Sprite<'_> {
    /// `drawInternal`.
    fn draw(&self, context: &mut GuiContext<'_>, at: Vec2, size: Vec2) {
        let image = context.host.image_size(self.location).map(pixels);
        let Some(image) = image.filter(|image| !has_no_area(*image)) else {
            return missing(context, at, size);
        };
        let start = self.region.map_or(Vec2::ZERO, |region| {
            Vec2::new(region.left as f32, region.up as f32)
        });
        // A region without a size is all of the image.
        let own = self.region.map(|region| pixels(region.size()));
        let sprite = own.filter(|own| !has_no_area(*own)).unwrap_or(image);

        let [left, top, right, bottom] = self.border.map(|width| width.max(0) as f32);
        let (left, right) = fit(left, right, sprite.x);
        let (top, bottom) = fit(top, bottom, sprite.y);
        // The four lines that cut it into nine, across and down: on the screen, and in the image.
        let on_screen = [
            at,
            at + Vec2::new(left, top),
            at + size - Vec2::new(right, bottom),
            at + size,
        ];
        let in_image = [
            Vec2::ZERO,
            Vec2::new(left, top),
            sprite - Vec2::new(right, bottom),
            sprite,
        ]
        .map(|line| (start + line) / image);

        let color = ColorUtils::to_vec4(self.color).to_array();
        let is_clamped = self.wrap == WrapMode::Clamp;
        let mut mesh = Mesh::new(VertexFormat::Plain);
        for row in 0..3 {
            for column in 0..3 {
                let quad = cell(&on_screen, &in_image, column, row);
                if !has_no_area(quad.size) && (is_clamped || (column, row) != (1, 1)) {
                    mesh.quad(quad, &color);
                }
            }
        }
        context.draw_mesh(Material::Image(self.location.to_owned()), mesh);
        if !is_clamped {
            let middle = cell(&on_screen, &in_image, 1, 1);
            let tile = sprite - Vec2::new(left + right, top + bottom);
            let mut mesh = Mesh::new(VertexFormat::Tiled);
            add_tiles(&mut mesh, middle, tile, self.wrap, &color);
            context.draw_mesh(Material::Tiled(self.location.to_owned()), mesh);
        }
    }
}

fn pixels(size: Size) -> Vec2 {
    Vec2::new(size.width as f32, size.height as f32)
}

/// Two opposite borders made to fit in `length`, if together they are more.
fn fit(before: f32, after: f32, length: f32) -> (f32, f32) {
    let scale = (length / (before + after)).min(1.0);
    if scale < 1.0 {
        (before * scale, after * scale)
    } else {
        (before, after)
    }
}

/// One of the nine parts between four lines.
fn cell(on_screen: &[Vec2; 4], in_image: &[Vec2; 4], column: usize, row: usize) -> Quad {
    let corner =
        |lines: &[Vec2; 4], after: usize| Vec2::new(lines[column + after].x, lines[row + after].y);
    let position = corner(on_screen, 0);
    Quad {
        position,
        size: corner(on_screen, 1) - position,
        uv: [corner(in_image, 0), corner(in_image, 1)],
    }
}

/// `drawWrapQuad` — the part of the image on `quad` again and again, each time as large as `tile`.
fn add_tiles(mesh: &mut Mesh, quad: Quad, tile: Vec2, wrap: WrapMode, color: &[f32; 4]) {
    if has_no_area(quad.size) || has_no_area(tile) {
        return;
    }
    let [from, to] = quad.uv;
    let mode = match wrap {
        WrapMode::Clamp => 0.0,
        WrapMode::Repeat => 1.0,
        WrapMode::MirroredRepeat => 2.0,
    };
    let bounds = [from.x, from.y, to.x, to.y, mode];
    let uv = [from, from + quad.size / tile * (to - from)];
    mesh.quad(Quad { uv, ..quad }, &[&color[..], &bounds].concat());
}

/// `GuiSpriteScaling` — how a sprite of the GUI atlas is made to fit a box. The sizes are in its own
/// pixels, which its image may have more or fewer of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpriteScaling {
    /// `Stretch`.
    #[default]
    Stretch,
    /// `Tile`.
    Tile(Size),
    /// `NineSlice`: the corners as they are, and the rest tiled between them.
    NineSlice {
        /// How large the sprite is.
        size: Size,
        /// How much of it is border: left, top, right, bottom.
        border: [i32; 4],
    },
}

impl SpriteScaling {
    /// `GuiMetadataSection.TYPE` — reads the `.mcmeta` file of a sprite. `None` for one that says
    /// something else than Minecraft lets it.
    pub fn parse(metadata: &Value) -> Option<Self> {
        let Some(scaling) = metadata.pointer("/gui/scaling") else {
            return Some(Self::Stretch);
        };
        let number = |value: &Value| value.as_i64().and_then(|n| i32::try_from(n).ok());
        let positive = |name: &str| number(&scaling[name]).filter(|n| *n > 0);
        match scaling["type"].as_str()? {
            "stretch" => Some(Self::Stretch),
            "tile" => Some(Self::Tile(Size::of(
                positive("width")?,
                positive("height")?,
            ))),
            "nine_slice" => {
                let (width, height) = (positive("width")?, positive("height")?);
                let border = &scaling["border"];
                let border = match number(border) {
                    Some(all) => [Some(all); 4],
                    None => ["left", "top", "right", "bottom"].map(|side| number(&border[side])),
                };
                let [Some(left), Some(top), Some(right), Some(bottom)] = border else {
                    return None;
                };
                let border = [left, top, right, bottom];
                let is_valid = border.iter().all(|width| *width >= 0)
                    && left.checked_add(right)? < width
                    && top.checked_add(bottom)? < height;
                is_valid.then_some(Self::NineSlice {
                    size: Size::of(width, height),
                    border,
                })
            }
            _ => None,
        }
    }
}

/// `TextureAtlasSprite` — a named part of an image.
#[derive(Clone, Debug, PartialEq)]
pub struct AtlasSprite {
    /// `atlasLocation` — the image it is in.
    pub image: String,
    /// `getU0` and `getV0`, `getU1` and `getV1`.
    pub uv: [Vec2; 2],
    /// `getSpriteScaling`.
    pub scaling: SpriteScaling,
}

/// `VanillaSpriteTexture.drawInternal`.
fn atlas_sprite(context: &mut GuiContext<'_>, at: Vec2, size: Vec2, location: &str, color: i32) {
    let Some(sprite) = context.host.atlas_sprite(location) else {
        return missing(context, at, size);
    };
    let [from, to] = sprite.uv;
    let color_parts = ColorUtils::to_vec4(color).to_array();
    // Part of the sprite, tiled on part of the box.
    let tiles = |mesh: &mut Mesh, own: Vec2, place: (Vec2, Vec2), part: (Vec2, Vec2)| {
        let uv = [part.0, part.0 + part.1].map(|corner| from + corner / own * (to - from));
        let (position, size) = place;
        let quad = Quad { position, size, uv };
        add_tiles(mesh, quad, part.1, WrapMode::Repeat, &color_parts);
    };
    let mut mesh = Mesh::new(VertexFormat::Tiled);
    match sprite.scaling {
        SpriteScaling::Stretch => {
            let (position, uv) = (at, sprite.uv);
            return image(context, &sprite.image, Quad { position, size, uv }, color);
        }
        SpriteScaling::Tile(own) => {
            let own = pixels(own);
            tiles(&mut mesh, own, (at, size), (Vec2::ZERO, own));
        }
        SpriteScaling::NineSlice { size: own, border } => {
            let own = pixels(own);
            let [left, top, right, bottom] = border.map(|width| width as f32);
            // A border that does not fit is cut off, and not made smaller. One on the far side shows
            // where it begins.
            let across = [left.min(size.x / 2.0), right.min(size.x / 2.0)];
            let down = [top.min(size.y / 2.0), bottom.min(size.y / 2.0)];
            // For each third: where it is and how long, on the box and in the sprite.
            let thirds = |whole: f32, shown: [f32; 2], own: f32, border: [f32; 2]| {
                let middle = (whole - shown[0] - shown[1], own - border[0] - border[1]);
                [
                    ((0.0, shown[0]), (0.0, border[0])),
                    ((shown[0], middle.0), (border[0], middle.1)),
                    ((whole - shown[1], shown[1]), (own - border[1], border[1])),
                ]
            };
            for (y, part_y) in thirds(size.y, down, own.y, [top, bottom]) {
                for (x, part_x) in thirds(size.x, across, own.x, [left, right]) {
                    let place = (at + Vec2::new(x.0, y.0), Vec2::new(x.1, y.1));
                    let part = (Vec2::new(part_x.0, part_y.0), Vec2::new(part_x.1, part_y.1));
                    tiles(&mut mesh, own, place, part);
                }
            }
        }
    }
    context.draw_mesh(Material::Tiled(sprite.image), mesh);
}

/// The images and sprites that lie in the asset folders, for a
/// [`GuiHost`](crate::gui::ui::rendering::GuiHost) to answer from. Each is looked at once; make a new
/// one when the packs change.
///
/// Every sprite is an image of its own here. A game that packs them into an atlas answers for itself.
// shortcut: a sprite with an `animation` in its metadata shows all of its frames at once, read that when
// a GUI comes with one.
pub struct AssetImages {
    files: AssetFiles,
    sizes: RefCell<HashMap<String, Option<Size>>>,
    sprites: RefCell<HashMap<String, Option<AtlasSprite>>>,
}

impl AssetImages {
    /// Over these files.
    pub fn new(files: AssetFiles) -> Self {
        Self {
            files,
            sizes: RefCell::default(),
            sprites: RefCell::default(),
        }
    }

    /// `SpriteTexture.getImageSize` — of the image `namespace:path`, as its header has it. `None` when
    /// there is none or it is not a PNG, where Java has it be one pixel.
    pub fn image_size(&self, location: &str) -> Option<Size> {
        let mut sizes = self.sizes.borrow_mut();
        let read = || png_size(&self.find(location)?);
        *sizes.entry(location.to_owned()).or_insert_with(read)
    }

    /// `GuiSpriteManager.getSprite` and `getSpriteScaling` — `minecraft:toast/recipe_book` is in
    /// `textures/gui/sprites`. One whose metadata makes no sense is stretched.
    pub fn atlas_sprite(&self, location: &str) -> Option<AtlasSprite> {
        let read = || {
            let (namespace, path) = location.split_once(':')?;
            let image = format!("{namespace}:textures/gui/sprites/{path}.png");
            self.image_size(&image)?;
            let metadata = self.find(&format!("{image}.mcmeta"));
            let metadata = metadata.and_then(|file| FileUtility::load_json::<Value>(&file).ok());
            let scaling = metadata.and_then(|metadata| SpriteScaling::parse(&metadata));
            Some(AtlasSprite {
                image,
                uv: [Vec2::ZERO, Vec2::ONE],
                scaling: scaling.unwrap_or_default(),
            })
        };
        let mut sprites = self.sprites.borrow_mut();
        let sprite = sprites.entry(location.to_owned()).or_insert_with(read);
        sprite.clone()
    }

    fn find(&self, location: &str) -> Option<std::path::PathBuf> {
        let (namespace, path) = location.split_once(':')?;
        self.files.find(namespace, path)
    }
}

/// The size in the header of a PNG file, which begins with its signature, the length and the name of the
/// first chunk, and then the two numbers.
fn png_size(file: &Path) -> Option<Size> {
    let mut header = [0; 24];
    File::open(file).ok()?.read_exact(&mut header).ok()?;
    let is_png = header.starts_with(b"\x89PNG\r\n\x1a\n") && &header[12..16] == b"IHDR";
    let number = |at: usize| {
        let bytes = header.get(at..at + 4)?.try_into().ok()?;
        i32::try_from(u32::from_be_bytes(bytes)).ok()
    };
    is_png.then_some(Size::of(number(16)?, number(20)?))
}

/// `IGuiTexture.getTextureFromFile` — `namespace:path` for a file in some `assets` folder. `None` for
/// any other, and for one whose name no resource location can have.
pub fn texture_location(file: &str) -> Option<String> {
    let file = file.replace('\\', "/");
    let (_, inside) = file.split_once("assets/")?;
    let (namespace, path) = inside.split_once('/')?;
    identifier(&format!("{namespace}:{path}"))
}

/// `ShaderTexture.getShaderFromFile` — the same for the `.json` of a core shader, by the name that
/// [`TextureShape::Shader`] has it under.
pub fn shader_location(file: &str) -> Option<String> {
    let location = texture_location(file)?;
    let (namespace, path) = location.split_once(':')?;
    let (_, name) = path.split_once("shaders/core/")?;
    identifier(&format!("{namespace}:{}", name.strip_suffix(".json")?))
}

// ---- animation ----

/// A [`Transform2D`] as the LSS text of it.
mod transform_text {
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    use super::Transform2D;

    pub fn serialize<S: Serializer>(transform: &Transform2D, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(transform)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Transform2D, D::Error> {
        let text = String::deserialize(from)?;
        Transform2D::parse(&text).ok_or_else(|| D::Error::custom("not a transform"))
    }
}

/// `AnimationTexture` — an image cut into cells, shown one after the other and over again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AnimationTexture {
    /// The image.
    pub image_location: String,
    /// How many cells it has across, and as many down. Not how large one is, whatever Java calls it.
    pub cell_size: u32,
    /// The first cell shown, counted from 0 along the rows.
    pub from: u32,
    /// The last.
    pub to: u32,
    /// How many ticks a cell stays after its first.
    pub animation: u32,
    /// ARGB.
    pub color: i32,
    /// `transform2D`.
    #[serde(
        with = "transform_text",
        skip_serializing_if = "Transform2D::is_identity"
    )]
    pub transform: Transform2D,
}

impl Default for AnimationTexture {
    fn default() -> Self {
        Self {
            image_location: "ldlib2:textures/gui/particles.png".to_owned(),
            cell_size: 8,
            from: 32,
            to: 44,
            animation: 1,
            color: -1,
            transform: Transform2D::IDENTITY,
        }
    }
}

impl AnimationTexture {
    /// `updateTick` — the cell shown at a tick, counted from when the first came up. After the last
    /// comes the first again. If that is behind it, only the first is shown.
    pub fn frame_at(&self, tick: u64) -> u32 {
        let frames = u64::from(self.to.saturating_sub(self.from)) + 1;
        let round = frames.saturating_mul(u64::from(self.animation) + 1);
        // From the middle of the tick, so that rounding cannot fall into the cell before.
        let fraction = ((tick % round) as f64 + 0.5) / round as f64;
        let cells = KeyFrames::between(
            |from: &f64, to: &f64, part| from + (to - from) * f64::from(part),
            f64::from(self.from),
            f64::from(self.from) + frames as f64,
        );
        (cells.value(fraction as f32) as u32).min(self.to.max(self.from))
    }
}

impl GuiTexture for AnimationTexture {
    /// `drawInternal`.
    fn draw(&self, context: &mut GuiContext<'_>, position: Vec2, size: Vec2) {
        if has_no_area(size) {
            return;
        }
        let across = self.cell_size.max(1);
        let frame = self.frame_at(context.input.tick);
        let cell = Vec2::new((frame % across) as f32, (frame / across) as f32);
        let uv = [cell, cell + 1.0].map(|corner| corner / across as f32);
        transformed(context, &self.transform, position, size, |context| {
            let quad = Quad { position, size, uv };
            image(context, &self.image_location, quad, self.color);
        });
    }
}

/// The stacks of a [`StackTexture`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stacks {
    /// `ItemStackTexture.items`.
    Items(Vec<ItemStack>),
    /// `FluidStackTexture.fluids`, each `{"id": …, "amount": …}`.
    Fluids(Vec<Value>),
}

/// `ItemStackTexture` and `FluidStackTexture` — a stack, or several in turn, a second each.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StackTexture {
    /// What is shown.
    #[serde(flatten)]
    pub stacks: Stacks,
    /// ARGB.
    #[serde(default = "white")]
    pub color: i32,
    /// `transform2D`.
    #[serde(
        default,
        with = "transform_text",
        skip_serializing_if = "Transform2D::is_identity"
    )]
    pub transform: Transform2D,
}

fn white() -> i32 {
    -1
}

impl StackTexture {
    /// `new ItemStackTexture(items)` and `new FluidStackTexture(fluids)`.
    pub fn new(stacks: Stacks) -> Self {
        Self {
            stacks,
            color: -1,
            transform: Transform2D::IDENTITY,
        }
    }

    /// What to draw on the box at a tick. `None` for an empty stack, `isEmpty`, and for none.
    fn content(&self, tick: u64, position: Vec2, size: Vec2) -> Option<HostContent> {
        let shown = |count: usize| usize::try_from(tick / TICKS_PER_STACK % count as u64).ok();
        match &self.stacks {
            Stacks::Items(items) if !items.is_empty() => {
                let stack = items.get(shown(items.len())?)?;
                (stack.count > 0 && stack.id != "minecraft:air").then(|| HostContent::Item {
                    stack: stack.clone(),
                    position,
                    size,
                })
            }
            Stacks::Fluids(fluids) if !fluids.is_empty() => {
                let stack = fluids.get(shown(fluids.len())?)?;
                let is_empty = stack["amount"].as_i64().is_none_or(|amount| amount <= 0)
                    || stack["id"] == "minecraft:empty";
                (!is_empty).then(|| HostContent::Fluid {
                    stack: stack.clone(),
                    position,
                    size,
                })
            }
            Stacks::Items(_) | Stacks::Fluids(_) => None,
        }
    }
}

impl GuiTexture for StackTexture {
    /// `drawInternal`.
    fn draw(&self, context: &mut GuiContext<'_>, position: Vec2, size: Vec2) {
        if has_no_area(size) {
            return;
        }
        if let Some(content) = self.content(context.input.tick, position, size) {
            transformed(context, &self.transform, position, size, |context| {
                context.draw_stack(content, self.color);
            });
        }
    }
}

// ---- text ----

/// `TextTexture.TextType` — where a text goes, and what is done with one that is too long.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TextType {
    /// All lines, each in the middle.
    #[default]
    Normal,
    /// The first line, and two dots if there are more. Rolls under the pointer.
    Hide,
    /// The first line. Rolls under the pointer.
    Roll,
    /// Rolls if it is more than a line.
    RollAlways,
    /// All lines, on the left.
    Left,
    /// All lines, on the right.
    Right,
    /// [`Self::Hide`], on the left.
    LeftHide,
    /// [`Self::Roll`], on the left.
    LeftRoll,
    /// [`Self::RollAlways`], on the left.
    LeftRollAlways,
}

/// `TextTexture` — text as a picture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextTexture {
    /// What it says, as it is.
    pub text: String,
    /// ARGB.
    pub color: i32,
    /// ARGB, and 0 for none.
    pub background_color: i32,
    /// How wide a line may be, in GUI units. With 0 there is one line.
    pub width: i32,
    /// How fast it rolls. 0 stops it half way.
    pub roll_speed: f32,
    /// `dropShadow`.
    pub drop_shadow: bool,
    /// `type`.
    #[serde(rename = "type")]
    pub kind: TextType,
    /// `transform2D`.
    #[serde(
        with = "transform_text",
        skip_serializing_if = "Transform2D::is_identity"
    )]
    pub transform: Transform2D,
}

impl Default for TextTexture {
    fn default() -> Self {
        Self {
            text: "A".to_owned(),
            color: -1,
            background_color: 0,
            width: 50,
            roll_speed: 1.0,
            drop_shadow: false,
            kind: TextType::Normal,
            transform: Transform2D::IDENTITY,
        }
    }
}

impl TextTexture {
    /// `TextTexture.raw(text)` — in one line and with a shadow.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            width: 0,
            drop_shadow: true,
            ..Self::default()
        }
    }

    /// `texts` — never none.
    fn lines(&self, context: &GuiContext<'_>) -> Vec<String> {
        let mut lines = if self.width > 0 {
            context.host.split_lines(&self.text, self.width as f32)
        } else {
            Vec::new()
        };
        if lines.is_empty() {
            lines.push(self.text.clone());
        }
        lines
    }

    /// `graphics.drawString`, which goes to whole units.
    fn line(&self, context: &mut GuiContext<'_>, text: &str, at: Vec2) {
        context.draw_text(text, at.trunc(), self.color, self.drop_shadow);
    }

    fn draw_lines(&self, context: &mut GuiContext<'_>, position: Vec2, size: Vec2) {
        use TextType::{
            Hide, Left, LeftHide, LeftRoll, LeftRollAlways, Normal, Right, Roll, RollAlways,
        };
        let mut lines = self.lines(context);
        let is_long = lines.len() > 1;
        // How much of the room that is left over goes before the line.
        let indent = match self.kind {
            Normal | Hide | Roll | RollAlways => 0.5,
            Left | LeftHide | LeftRoll | LeftRollAlways => 0.0,
            Right => 1.0,
        };
        let rolls = match self.kind {
            Normal | Left | Right => false,
            RollAlways | LeftRollAlways => is_long,
            Hide | LeftHide | Roll | LeftRoll => is_long && is_pointed_at(context, position, size),
        };
        if rolls {
            return self.roll(context, position, size);
        }
        if !matches!(self.kind, Normal | Left | Right) {
            lines.truncate(1);
            if is_long && matches!(self.kind, Hide | LeftHide) {
                lines[0].push_str("..");
            }
        }
        let height = context.host.line_height();
        let top = (size.y - height * lines.len() as f32) / 2.0;
        for (row, line) in lines.iter().enumerate() {
            let left = (size.x - context.host.text_width(line)) * indent;
            let offset = Vec2::new(left, top + row as f32 * height);
            self.line(context, line, position + offset);
        }
    }

    /// `drawRollTextLine` — the whole text in one line, going by from right to left.
    fn roll(&self, context: &mut GuiContext<'_>, position: Vec2, size: Vec2) {
        let way = size.x + context.host.text_width(&self.text) + 10.0;
        let part = if self.roll_speed > 0.0 {
            let millis = (context.input.time.as_millis() % 1_000_000) as f32;
            (self.roll_speed * millis / 10.0 % way) / way
        } else {
            0.5
        };
        let top = (size.y - context.host.line_height()) / 2.0;
        context.push_scissor(position, size);
        let offset = Vec2::new(size.x - part * way, top);
        self.line(context, &self.text, position + offset);
        context.pop_scissor();
    }
}

/// `UIElement.isMouseOverRect`.
fn is_pointed_at(context: &GuiContext<'_>, position: Vec2, size: Vec2) -> bool {
    let (from, to) = (position.trunc(), position.trunc() + size.trunc());
    let is_within = |mouse: Vec2| mouse.cmpge(from).all() && mouse.cmplt(to).all();
    context.local_mouse().is_some_and(is_within)
}

impl GuiTexture for TextTexture {
    /// `drawInternal`. Text may be larger than its box, which may be none.
    fn draw(&self, context: &mut GuiContext<'_>, position: Vec2, size: Vec2) {
        transformed(context, &self.transform, position, size, |context| {
            if self.background_color != 0 {
                let background = (position.trunc(), size.trunc());
                fill(context, &[background], self.background_color);
            }
            self.draw_lines(context, position, size);
        });
    }
}

// ---- icons ----

/// The image that has many of the small icons.
const ICON_SHEET: &str = "ldlib2:textures/gui/icon/gdp_icons.png";

/// The icons with a file of their own in `textures/gui/icon`.
#[rustfmt::skip]
const ICON_FILES: [&str; 96] = [
    "rotation", "replay", "play_pause", "play", "stop", "resource", "palette", "resource_setting",
    "widget_setting", "widget_basic", "widget_group", "widget_container", "widget_custom", "cursor",
    "move", "link", "grid", "add", "save", "help", "copy", "paste", "cut", "close", "remove", "delete",
    "export", "import", "open_file", "add_file", "edit_file", "remove_file", "edit_on", "edit_off",
    "check", "history", "information", "mesh", "eye", "eye_off", "folder", "file", "project", "image",
    "json", "css", "xml", "radiobox_blank", "radiobox_marked", "play_empty", "play_fill",
    "checkbox_blank", "checkbox_marked", "transform_translate", "transform_rotate", "transform_scale",
    "global", "local", "window_minimize", "window_maximize", "window_restore", "window_close", "sort",
    "filter", "filter_check", "color", "picture", "material", "model", "translate", "gradient", "curve",
    "settings", "magnet", "left_click", "right_click", "screen", "camera", "page_fit",
    "collapse_vertical", "collapse_horizontal", "expand_vertical", "expand_horizontal", "nowrap",
    "wrap", "wrap_reverse", "editing", "non_editing", "resize_bottom_right", "node", "bool", "float",
    "int", "long", "string", "alert",
];

/// The icons on [`ICON_SHEET`]: where, how large, and turned by how many degrees.
#[rustfmt::skip]
const ICON_REGIONS: [(&str, [i32; 4], f32); 21] = [
    ("check_sprite", [72, 0, 12, 12], 0.0),
    ("down_arrow_no_bar", [36, 24, 12, 12], 0.0),
    ("down_arrow_no_bar_s", [114, 230, 5, 5], 0.0),
    ("down_arrow_no_bar_s_light", [126, 230, 5, 5], 0.0),
    ("down_arrow_no_bar_s_white", [132, 230, 5, 5], 0.0),
    ("up_arrow_no_bar", [48, 24, 12, 12], 0.0),
    ("up_arrow_no_bar_s", [114, 226, 5, 5], 0.0),
    ("up_arrow_no_bar_s_light", [126, 226, 5, 5], 0.0),
    ("up_arrow_no_bar_s_white", [132, 226, 5, 5], 0.0),
    ("left_arrow_no_bar", [0, 24, 12, 12], 0.0),
    ("left_arrow_no_bar_s", [154, 240, 5, 5], 0.0),
    ("left_arrow_no_bar_s_light", [174, 240, 5, 5], 0.0),
    ("left_arrow_no_bar_s_white", [184, 240, 5, 5], 0.0),
    ("right_arrow_no_bar", [12, 24, 12, 12], 0.0),
    ("right_arrow_no_bar_s", [158, 240, 5, 5], 0.0),
    ("right_arrow_no_bar_s_light", [178, 240, 5, 5], 0.0),
    ("right_arrow_no_bar_s_white", [188, 240, 5, 5], 0.0),
    ("arrow_left_right", [214, 191, 13, 7], 0.0),
    ("arrow_up_down", [219, 233, 7, 11], 0.0),
    ("arrow_lt_rb", [214, 191, 13, 7], 45.0),
    ("arrow_rt_lb", [214, 191, 13, 7], -45.0),
];

/// The icons in `textures/gui` itself.
const ICON_IMAGES: [&str; 5] = ["icon", "left", "up", "down", "right"];

fn icon_location(namespace: &str, name: &str) -> String {
    format!("{namespace}:textures/gui/icon/{name}.png")
}

/// `Icons` — the icons LDLib2 comes with.
pub struct Icons;

impl Icons {
    /// The icon Java has a constant for, by the name of that in lower case: `Icons.PLAY_PAUSE` is
    /// `play_pause`. `Icons.LSS` is `css`, as its file is called. `None` for a name there is no icon of.
    pub fn get(name: &str) -> Option<Texture> {
        if ICON_FILES.contains(&name) {
            return Some(Self::of("ldlib2", name));
        }
        let sprite = |location: &str, region: Option<Rect>| Texture {
            shape: TextureShape::Sprite {
                location: location.to_owned(),
                region,
                border: [0; 4],
            },
            ..Texture::default()
        };
        if ICON_IMAGES.contains(&name) {
            return Some(sprite(&format!("ldlib2:textures/gui/{name}.png"), None));
        }
        let (_, region, turn) = ICON_REGIONS.iter().find(|(own, ..)| *own == name)?;
        let [x, y, width, height] = *region;
        let mut icon = sprite(ICON_SHEET, Some(Rect::of_relative(x, y, width, height)));
        icon.transform.rotation = *turn;
        Some(icon)
    }

    /// `Icons.icon(modId, name)` — the icon of any mod, there or not.
    pub fn of(namespace: &str, name: &str) -> Texture {
        Texture {
            shape: TextureShape::Icon {
                namespace: namespace.to_owned(),
                name: name.to_owned(),
            },
            ..Texture::default()
        }
    }

    /// Every name [`Self::get`] knows.
    pub fn names() -> impl Iterator<Item = &'static str> {
        let regions = ICON_REGIONS.iter().map(|(name, ..)| *name);
        ICON_IMAGES.into_iter().chain(ICON_FILES).chain(regions)
    }
}

/// `Icons.FILE_ICONS` — which icon a file has, by the end of its name.
#[derive(Clone, Debug, PartialEq)]
pub struct FileIcons(BTreeMap<String, Texture>);

impl Default for FileIcons {
    /// Those Java starts out with.
    fn default() -> Self {
        let mut icons = Self(BTreeMap::new());
        icons.register(&Icons::of("ldlib2", "image"), &["png", "jpg", "jpeg"]);
        icons.register(&Icons::of("ldlib2", "json"), &["json", "nbt"]);
        icons.register(&Icons::of("ldlib2", "css"), &["lss"]);
        icons
    }
}

impl FileIcons {
    /// `registerFileIcon`.
    pub fn register(&mut self, icon: &Texture, suffixes: &[&str]) {
        for suffix in suffixes {
            self.0.insert(suffix.to_lowercase(), icon.clone());
        }
    }

    /// `getIcon` — for any other suffix, that of a file.
    pub fn get(&self, suffix: &str) -> Texture {
        let known = self.0.get(&suffix.to_lowercase()).cloned();
        known.unwrap_or_else(|| Icons::of("ldlib2", "file"))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::gui::ui::rendering::batch::{Batch, DrawList, Step};
    use crate::gui::ui::rendering::fixture::{TestHost, boxes, drawn, outline, vertices};
    use crate::gui::ui::rendering::{FrameInput, LayerClip};
    use crate::utils::assets::{AssetLayer, AssetMounts, PackAssets};
    use crate::utils::scope::Scope;

    const SHEET: &str = "a:sheet.png";

    fn texture(text: &str) -> Texture {
        Texture::parse(text).unwrap_or_else(|| panic!("{text} is a texture"))
    }

    /// With an image of 32 by 16 pixels.
    fn host() -> TestHost {
        TestHost {
            images: [(SHEET, Size::of(32, 16))].into(),
            ..TestHost::default()
        }
    }

    fn draw_at(
        host: &TestHost,
        texture: &dyn GuiTexture,
        at: [f32; 4],
        input: FrameInput,
    ) -> DrawList {
        let [x, y, width, height] = at;
        drawn(host, input, |context| {
            context.draw_texture(texture, Vec2::new(x, y), Vec2::new(width, height));
            let state = (context.pose(), context.scissor());
            assert_eq!(state, (glam::Mat4::IDENTITY, None), "it cleans up");
        })
    }

    /// Draws a texture given as LSS on a box.
    fn draw(text: &str, at: [f32; 4]) -> DrawList {
        draw_at(&host(), &texture(text), at, FrameInput::default())
    }

    #[track_caller]
    fn only(list: &DrawList) -> &Batch {
        let mut batches = list.batches();
        let batch = batches.next().expect("a draw call");
        assert!(batches.next().is_none(), "{:?}", outline(list));
        batch
    }

    /// The texture coordinates of each quad: `u0 v0 u1 v1`, up left and down right.
    fn uvs(list: &DrawList, batch: &Batch) -> Vec<[f32; 4]> {
        let vertices = vertices(list, batch, 5);
        let quads = vertices.chunks(4);
        quads
            .map(|quad| [quad[3][3], quad[3][4], quad[1][3], quad[1][4]])
            .collect()
    }

    // ---- shapes ----

    #[test]
    fn a_colour_is_a_quad_of_it() {
        let list = draw("#80ff0000", [1.0, 2.0, 3.0, 4.0]);
        let batch = only(&list);
        let red = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 128.0 / 255.0];
        let corner = |x: f32, y: f32| [&[x, y][..], &red].concat();
        assert_eq!(
            vertices(&list, batch, 9),
            [
                corner(1.0, 6.0),
                corner(4.0, 6.0),
                corner(4.0, 2.0),
                corner(1.0, 2.0)
            ]
        );
        assert_eq!(batch.material, Material::Fill);
    }

    #[test]
    fn a_box_without_an_area_draws_nothing_whatever_the_texture() {
        let sprites = "group(#fff, border(1, #fff), rect(#fff, 3, 1), sdf(#fff), sprite(a:sheet.png), \
                       sprite(a:gone.png), icon(play), shader(a:b), vanilla-sprite(a:b), built-in(x))";
        let sheet = AnimationTexture::default();
        let stack = StackTexture::new(Stacks::Items(vec![ItemStack::of("minecraft:stone", 1)]));
        for size in [
            [0.0, 0.0],
            [10.0, 0.0],
            [0.0, 10.0],
            [-5.0, 10.0],
            [f32::NAN, 10.0],
        ] {
            for texture in [&texture(sprites) as &dyn GuiTexture, &sheet, &stack] {
                let at = [5.0, 5.0, size[0], size[1]];
                let list = draw_at(&host(), texture, at, FrameInput::default());
                assert_eq!(list, DrawList::default(), "{size:?}");
            }
        }
        assert_eq!(draw("empty", [0.0, 0.0, 10.0, 10.0]), DrawList::default());
    }

    #[test]
    fn a_border_goes_around_the_box_or_inside_of_it() {
        let list = draw("border(2, #fff)", [10.0, 10.0, 20.0, 5.0]);
        assert_eq!(
            boxes(&list, only(&list)),
            [
                [8.0, 15.0, 24.0, 2.0],
                [8.0, 10.0, 2.0, 5.0],
                [30.0, 10.0, 2.0, 5.0],
                [8.0, 8.0, 24.0, 2.0],
            ]
        );
        let list = draw("border(-2, #fff)", [10.0, 10.0, 20.0, 5.0]);
        assert_eq!(
            boxes(&list, only(&list)),
            [
                [10.0, 10.0, 18.0, 2.0],
                [10.0, 12.0, 2.0, 3.0],
                [12.0, 13.0, 18.0, 2.0],
                [28.0, 10.0, 2.0, 3.0],
            ]
        );
        assert_eq!(
            draw("border(0, #fff)", [10.0, 10.0, 20.0, 5.0]),
            DrawList::default()
        );
        // Java's cast of `Math.abs(Integer.MIN_VALUE)` is negative.
        draw(
            &format!("border({}, #fff)", i32::MIN),
            [10.0, 10.0, 20.0, 5.0],
        );
    }

    #[test]
    fn a_square_box_is_five_quads_at_most() {
        let at = [0.0, 0.0, 20.0, 10.0];
        let list = draw("rect(#f00, 0, 2, #00f)", at);
        assert_eq!(
            boxes(&list, only(&list)),
            [
                [0.0, 0.0, 20.0, 10.0],
                [0.0, 0.0, 20.0, 2.0],
                [0.0, 8.0, 20.0, 2.0],
                [0.0, 2.0, 2.0, 6.0],
                [18.0, 2.0, 2.0, 6.0],
            ]
        );
        let colors = vertices(&list, only(&list), 9);
        assert_eq!(
            (&colors[0][5..], &colors[4][5..]),
            (&[1.0, 0.0, 0.0, 1.0][..], &[0.0, 0.0, 1.0, 1.0][..])
        );
        assert_eq!(
            boxes(&draw("rect(#f00)", at), only(&draw("rect(#f00)", at))).len(),
            1
        );
        // What is transparent is not drawn, and a border no wider than there is room for.
        let list = draw("rect(#00000000, 0, 50, #00f)", at);
        assert_eq!(
            boxes(&list, only(&list)),
            [[0.0, 0.0, 20.0, 5.0], [0.0, 5.0, 20.0, 5.0]]
        );
        assert_eq!(
            draw("rect(#00000000, 4, 1, #00000000)", at),
            DrawList::default()
        );
    }

    /// The triangles of a batch, by position.
    fn triangles(list: &DrawList, batch: &Batch) -> Vec<[Vec2; 3]> {
        let points = vertices(list, batch, 2);
        let indices = &list.indices[batch.indices.clone()];
        let point = |index: u16| Vec2::from_slice(&points[usize::from(index)]);
        let corners = indices.chunks(3);
        corners
            .map(|corners| [point(corners[0]), point(corners[1]), point(corners[2])])
            .collect()
    }

    /// Twice the area, negative when it goes counterclockwise on a screen, whose `y` is down.
    fn turn([a, b, c]: [Vec2; 3]) -> f32 {
        (b - a).perp_dot(c - a)
    }

    #[test]
    fn a_rounded_box_is_a_fan_that_leaves_out_its_corners() {
        let list = draw(
            "rect(#fff, 4 0 2 100, 0, #000, 32)",
            [10.0, 20.0, 20.0, 10.0],
        );
        let batch = only(&list);
        assert_eq!(batch.vertex_count, 1 + 4 * 33);
        let triangles = triangles(&list, batch);
        assert!(
            triangles.iter().all(|corners| turn(*corners) <= 1e-3),
            "all face the viewer"
        );
        let area: f32 = triangles.iter().map(|corners| -turn(*corners) / 2.0).sum();
        // The last radius is no more than half the height.
        let corners: f32 = [4.0_f32, 0.0, 2.0, 5.0]
            .map(|radius| radius * radius)
            .iter()
            .sum();
        let exact = 200.0 - corners * (1.0 - std::f32::consts::FRAC_PI_4);
        assert!((area - exact).abs() < 0.1, "{area} {exact}");
        let points = vertices(&list, batch, 2);
        let has = |x: f32, y: f32| {
            points
                .iter()
                .any(|point| Vec2::from_slice(point).abs_diff_eq(Vec2::new(x, y), 1e-4))
        };
        // The first is up left and the others follow clockwise.
        assert!(has(10.0, 24.0) && has(14.0, 20.0) && !has(10.0, 20.0));
        assert!(has(30.0, 20.0));
        assert!(has(30.0, 28.0) && has(28.0, 30.0));
        assert!(has(15.0, 30.0) && has(10.0, 25.0));
    }

    #[test]
    fn an_outline_is_a_ring_between_two_of_them() {
        let list = draw("rect(#00000000, 4, 1, #fff, 32)", [0.0, 0.0, 20.0, 10.0]);
        let batch = only(&list);
        assert_eq!(batch.vertex_count, 2 * 4 * 33);
        let triangles = triangles(&list, batch);
        assert!(triangles.iter().all(|corners| turn(*corners) <= 1e-3));
        let area: f32 = triangles.iter().map(|corners| -turn(*corners) / 2.0).sum();
        let rounded = |width: f32, height: f32, radius: f32| {
            width * height - 4.0 * radius * radius * (1.0 - std::f32::consts::FRAC_PI_4)
        };
        let exact = rounded(20.0, 10.0, 4.0) - rounded(18.0, 8.0, 3.0);
        assert!((area - exact).abs() < 0.1, "{area} {exact}");
    }

    #[test]
    fn a_stylesheet_cannot_ask_for_too_many_corners_or_too_few() {
        let at = [0.0, 0.0, 20.0, 10.0];
        let count = |segments: &str| {
            only(&draw(&format!("rect(#fff, 4, 9, #000, {segments})"), at)).vertex_count
        };
        assert_eq!(count("2147483647"), 1 + 3 * 4 * 257);
        assert_eq!([count("0"), count("-8"), count("1")], [1 + 3 * 4 * 2; 3]);
    }

    #[test]
    fn a_smooth_box_carries_its_shape_in_every_vertex() {
        let list = draw("sdf(#f00, 1 2 3 4, 1.5, #00f)", [10.0, 20.0, 8.0, 6.0]);
        let batch = only(&list);
        assert_eq!(batch.material, Material::Sdf);
        let corner = |x: f32, y: f32| -> Vec<f32> {
            #[rustfmt::skip]
            let rest = [
                1.0, 0.0, 0.0, 1.0,
                0.0, 0.0, 1.0, 1.0,
                1.0, 2.0, 3.0, 4.0,
                4.0, 3.0, 1.5,
            ];
            [&[14.0 + x, 23.0 + y, 0.0, x, y][..], &rest].concat()
        };
        assert_eq!(
            vertices(&list, batch, 20),
            [
                corner(-5.0, 4.0),
                corner(5.0, 4.0),
                corner(5.0, -4.0),
                corner(-5.0, -4.0)
            ]
        );
    }

    #[test]
    fn a_shader_is_given_the_box_and_the_pointer() {
        let input = FrameInput {
            mouse: Vec2::new(7.0, 8.0),
            ..FrameInput::default()
        };
        let list = draw_at(
            &host(),
            &texture("shader(a:fbm)"),
            [1.0, 2.0, 3.0, 4.0],
            input,
        );
        let expected = Material::Shader {
            location: "a:fbm".to_owned(),
            rect: Vec4::new(1.0, 2.0, 3.0, 4.0),
            mouse: input.mouse,
        };
        assert_eq!(only(&list).material, expected);
        assert_eq!(uvs(&list, only(&list)), [[0.0, 1.0, 1.0, 0.0]]);
    }

    #[test]
    fn a_transform_is_about_the_box_and_around_the_whole_group() {
        let list = draw(
            "group(#fff, border(-1, #fff)) scale(0.5) translate(10, 0)",
            [0.0, 0.0, 20.0, 20.0],
        );
        assert_eq!(
            boxes(&list, only(&list))[..2],
            [[15.0, 5.0, 10.0, 10.0], [15.0, 5.0, 9.5, 0.5]]
        );
    }

    #[test]
    fn a_closure_is_a_texture() {
        let dynamic = |context: &mut GuiContext<'_>, at: Vec2, size: Vec2| {
            let color = if context.input.tick == 0 {
                "#f00"
            } else {
                "empty"
            };
            texture(color).draw(context, at, size);
        };
        let at = [0.0, 0.0, 9.0, 9.0];
        let input = |tick| FrameInput {
            tick,
            ..FrameInput::default()
        };
        assert_eq!(outline(&draw_at(&host(), &dynamic, at, input(0))), ["fill"]);
        assert_eq!(
            draw_at(&host(), &dynamic, at, input(1)),
            DrawList::default()
        );
        // And so it can be a mask.
        let list = drawn(&host(), input(0), |context| {
            context.push_layer(1.0, LayerClip::Mask(&dynamic, Vec2::ZERO, Vec2::ONE));
        });
        assert_eq!(outline(&list)[..2], [">0 cleared", "fill"]);
    }

    // ---- resources ----

    #[test]
    fn a_resource_is_drawn_in_the_colour_asked_for() {
        let mut host = host();
        host.resources = [
            (
                "built-in(panel)",
                "group(#fff, sprite(a:sheet.png)) color(#00ff00)",
            ),
            ("built-in(red)", "built-in(panel) color(#ff0000)"),
            ("built-in(tiles)", "sprite(a:sheet.png)"),
        ]
        .map(|(name, text)| (name.to_owned(), texture(text)))
        .into();
        let at = [0.0, 0.0, 16.0, 16.0];
        let draw = |text: &str| draw_at(&host, &texture(text), at, FrameInput::default());
        let color = |list: &DrawList| {
            let of = |batch: &Batch| vertices(list, batch, 9)[0][5..].to_vec();
            list.batches().map(of).collect::<Vec<_>>()
        };
        let list = draw("built-in(panel)");
        assert_eq!(outline(&list), ["fill", "image a:sheet.png"]);
        assert_eq!(color(&list), [[0.0, 1.0, 0.0, 1.0]; 2]);
        // Its own colour reaches through another resource.
        assert_eq!(color(&draw("built-in(red)")), [[1.0, 0.0, 0.0, 1.0]; 2]);
        assert_eq!(
            outline(&draw("built-in(tiles) wrap(repeat)")),
            ["tiled a:sheet.png"]
        );
        assert_eq!(
            outline(&draw("built-in(nothing)")),
            ["image minecraft:missingno"]
        );
        assert_eq!(outline(&draw("file(panel)")), ["image minecraft:missingno"]);
    }

    #[test]
    fn a_resource_inside_itself_ends() {
        let mut host = host();
        host.resources = [
            ("built-in(a)", "group(#fff, built-in(b), built-in(b))"),
            ("built-in(b)", "group(built-in(a), built-in(a))"),
        ]
        .map(|(name, text)| (name.to_owned(), texture(text)))
        .into();
        let list = draw_at(
            &host,
            &texture("built-in(a)"),
            [0.0, 0.0, 9.0, 9.0],
            FrameInput::default(),
        );
        assert_eq!(outline(&list), ["fill", "image minecraft:missingno"]);
        assert_eq!(boxes(&list, list.batches().last().unwrap()).len(), 4);
        // The same one side by side is no circle.
        host.resources
            .insert("built-in(b)".to_owned(), texture("#000"));
        let list = draw_at(
            &host,
            &texture("built-in(a)"),
            [0.0, 0.0, 9.0, 9.0],
            FrameInput::default(),
        );
        assert_eq!(boxes(&list, only(&list)).len(), 3);
    }

    #[test]
    fn resources_that_name_each_other_cannot_go_on_without_end() {
        // As much stack as the main thread of a program has on Windows.
        let thread = std::thread::Builder::new().stack_size(1 << 20);
        let result = thread.spawn(draw_resources_without_end).unwrap().join();
        assert!(result.is_ok());
    }

    fn draw_resources_without_end() {
        // Each names the next one: once, and then twice over, which doubles with every step.
        for (length, text) in [
            (5_000, "built-in(NEXT)"),
            (30, "group(built-in(NEXT), built-in(NEXT))"),
        ] {
            let mut host = host();
            host.resources = (0..length)
                .map(|at| {
                    let next = text.replace("NEXT", &(at + 1).to_string());
                    (format!("built-in({at})"), texture(&next))
                })
                .collect();
            let last = format!("built-in({length})");
            host.resources.insert(last, texture("#fff"));
            // Drawn twice, for one texture must not use up what the next may.
            let list = drawn(&host, FrameInput::default(), |context| {
                for _ in 0..2 {
                    context.draw_texture(&texture("built-in(0)"), Vec2::ZERO, Vec2::ONE);
                }
                context.draw_texture(&texture("built-in(29)"), Vec2::ZERO, Vec2::ONE);
            });
            let count = list.stats.command_count();
            assert!((3..5_000).contains(&count), "{count}");
            let images = list
                .stats
                .commands
                .get("image")
                .copied()
                .unwrap_or_default();
            assert!(images > 0, "what is left out shows as missing");
        }
    }

    #[test]
    fn a_smooth_box_without_a_proper_outline_has_none() {
        let list = draw("sdf(#f00, -3, -5, #00f)", [10.0, 20.0, 8.0, 6.0]);
        let vertex = &vertices(&list, only(&list), 20)[0];
        // The radii, half the size, and the width of the outline.
        assert_eq!(vertex[13..], [0.0, 0.0, 0.0, 0.0, 4.0, 3.0, 0.0]);
    }

    // ---- sprites ----

    #[test]
    fn a_sprite_is_all_of_its_image_or_part_of_it() {
        let list = draw("sprite(a:sheet.png) color(#ff0000)", [1.0, 2.0, 50.0, 60.0]);
        assert_eq!(boxes(&list, only(&list)), [[1.0, 2.0, 50.0, 60.0]]);
        assert_eq!(uvs(&list, only(&list)), [[0.0, 0.0, 1.0, 1.0]]);
        assert_eq!(
            vertices(&list, only(&list), 9)[0][5..],
            [1.0, 0.0, 0.0, 1.0]
        );
        let list = draw("sprite(a:sheet.png, 8, 4, 16, 8)", [0.0, 0.0, 50.0, 60.0]);
        assert_eq!(uvs(&list, only(&list)), [[0.25, 0.25, 0.75, 0.75]]);
        // Without a size of its own it has that of the image, from where it starts.
        let list = draw("sprite(a:sheet.png, 8, 4, 0, 0)", [0.0, 0.0, 50.0, 60.0]);
        assert_eq!(uvs(&list, only(&list)), [[0.25, 0.25, 1.25, 1.25]]);
        assert_eq!(
            outline(&draw("sprite(a:gone.png)", [0.0, 0.0, 9.0, 9.0])),
            ["image minecraft:missingno"]
        );
    }

    #[test]
    fn the_border_of_a_sprite_keeps_its_size() {
        let list = draw(
            "sprite(a:sheet.png, 0, 0, 32, 16, 8, 4, 16, 2)",
            [10.0, 0.0, 74.0, 36.0],
        );
        let batch = only(&list);
        let (left, middle, right) = ((10.0, 8.0), (18.0, 50.0), (68.0, 16.0));
        let (top, center, bottom) = ((0.0, 4.0), (4.0, 30.0), (34.0, 2.0));
        let mut expected = Vec::new();
        for (y, height) in [top, center, bottom] {
            for (x, width) in [left, middle, right] {
                expected.push([x, y, width, height]);
            }
        }
        assert_eq!(boxes(&list, batch), expected);
        let uvs = uvs(&list, batch);
        assert_eq!(uvs[0], [0.0, 0.0, 0.25, 0.25]);
        assert_eq!(uvs[4], [0.25, 0.25, 0.5, 0.875]);
        assert_eq!(uvs[8], [0.5, 0.875, 1.0, 1.0]);
    }

    #[test]
    fn borders_that_do_not_fit_are_made_to() {
        // Wider than the sprite: 24 and 8 share its 16 pixels as 12 and 4.
        let list = draw(
            "sprite(a:sheet.png, 0, 0, 16, 16, 24, 0, 8, 0)",
            [0.0, 0.0, 40.0, 10.0],
        );
        assert_eq!(
            boxes(&list, only(&list)),
            [
                [0.0, 0.0, 12.0, 10.0],
                [12.0, 0.0, 24.0, 10.0],
                [36.0, 0.0, 4.0, 10.0]
            ]
        );
        let shares = uvs(&list, only(&list));
        assert_eq!(
            [shares[0][2], shares[1][2], shares[2][2]],
            [0.375, 0.375, 0.5]
        );
        // Wider than the box: only the corners are left, over each other.
        let list = draw(
            "sprite(a:sheet.png, 0, 0, 32, 16, 8, 0, 8, 0)",
            [0.0, 0.0, 10.0, 10.0],
        );
        assert_eq!(
            boxes(&list, only(&list)),
            [[0.0, 0.0, 8.0, 10.0], [2.0, 0.0, 8.0, 10.0]]
        );
        // A negative one is none.
        let list = draw(
            "sprite(a:sheet.png, 0, 0, 32, 16, -8, -8, -8, -8)",
            [0.0, 0.0, 10.0, 10.0],
        );
        assert_eq!(boxes(&list, only(&list)), [[0.0, 0.0, 10.0, 10.0]]);
    }

    #[test]
    fn the_middle_of_a_sprite_can_repeat() {
        let list = draw(
            "sprite(a:sheet.png, 0, 0, 16, 16, 4, 4, 4, 4) wrap(mirrored-repeat)",
            [0.0, 0.0, 32.0, 20.0],
        );
        assert_eq!(outline(&list), ["image a:sheet.png", "tiled a:sheet.png"]);
        let batches: Vec<_> = list.batches().collect();
        assert_eq!(boxes(&list, batches[0]).len(), 8);
        assert_eq!(boxes(&list, batches[1]), [[4.0, 4.0, 24.0, 12.0]]);
        // Three of the middle's 8 pixels across, and one and a half down.
        assert_eq!(uvs(&list, batches[1]), [[0.125, 0.25, 0.875, 1.0]]);
        assert_eq!(
            vertices(&list, batches[1], 14)[0][9..],
            [0.125, 0.25, 0.375, 0.75, 2.0]
        );
        // Nothing but border has no middle.
        let list = draw(
            "sprite(a:sheet.png, 0, 0, 8, 16, 4, 4, 4, 4) wrap(repeat)",
            [0.0, 0.0, 32.0, 20.0],
        );
        assert_eq!(outline(&list), ["image a:sheet.png"]);
    }

    // ---- sprites of the atlas ----

    fn atlas(scaling: SpriteScaling) -> TestHost {
        let sprite = AtlasSprite {
            image: "a:atlas.png".to_owned(),
            uv: [Vec2::new(0.25, 0.5), Vec2::new(0.5, 0.75)],
            scaling,
        };
        TestHost {
            sprites: [("a:button", sprite)].into(),
            ..TestHost::default()
        }
    }

    type Blit = ([f32; 4], [f32; 4]);

    /// `blitTiledSpriteFloat`, a quad for each tile: a box, and `u0 v0 u1 v1` in the sprite.
    fn java_tiles(out: &mut Vec<Blit>, own: [f32; 2], at: [f32; 4], part: [f32; 4]) {
        let [x, y, width, height] = at;
        let [u, v, part_width, part_height] = part;
        if width <= 0.0 || height <= 0.0 || part_width <= 0.0 || part_height <= 0.0 {
            return;
        }
        let mut across = 0.0;
        while across < width {
            let shown = part_width.min(width - across);
            let mut down = 0.0;
            while down < height {
                let shown_down = part_height.min(height - down);
                let uv = [
                    u / own[0],
                    v / own[1],
                    (u + shown) / own[0],
                    (v + shown_down) / own[1],
                ];
                out.push(([x + across, y + down, shown, shown_down], uv));
                down += part_height;
            }
            across += part_width;
        }
    }

    /// `blitNineSlicedSpriteFloat`.
    fn java_nine_slice(own: [f32; 2], border: [f32; 4], at: [f32; 4]) -> Vec<Blit> {
        let [x, y, width, height] = at;
        let [w, h] = own;
        let [bl, bt, br, bb] = border;
        let (left, right) = (bl.min(width / 2.0), br.min(width / 2.0));
        let (top, bottom) = (bt.min(height / 2.0), bb.min(height / 2.0));
        let (middle, center) = (width - left - right, height - top - bottom);
        let mut out = Vec::new();
        if [width, height] == own {
            java_tiles(&mut out, own, at, [0.0, 0.0, w, h]);
            return out;
        }
        let (far, low) = (x + width - right, y + height - bottom);
        let mut tiles = |at, part| java_tiles(&mut out, own, at, part);
        // `blitSubSpriteFloat` is one tile of what is shown.
        tiles([x, y, left, top], [0.0, 0.0, left, top]);
        tiles([far, y, right, top], [w - br, 0.0, right, top]);
        tiles([x, low, left, bottom], [0.0, h - bb, left, bottom]);
        tiles([far, low, right, bottom], [w - br, h - bb, right, bottom]);
        tiles([x + left, y, middle, top], [bl, 0.0, w - bl - br, bt]);
        tiles(
            [x + left, low, middle, bottom],
            [bl, h - bb, w - bl - br, bb],
        );
        tiles([x, y + top, left, center], [0.0, bt, bl, h - bt - bb]);
        tiles([far, y + top, right, center], [w - br, bt, br, h - bt - bb]);
        tiles(
            [x + left, y + top, middle, center],
            [bl, bt, w - bl - br, h - bt - bb],
        );
        out
    }

    /// Where in the sprite a point of the screen shows, by Java's quads.
    fn java_uv(blits: &[Blit], point: Vec2) -> Option<Vec2> {
        blits
            .iter()
            .rev()
            .find_map(|([x, y, width, height], [u0, v0, u1, v1])| {
                let part = (point - Vec2::new(*x, *y)) / Vec2::new(*width, *height);
                let is_on = part.cmpge(Vec2::ZERO).all() && part.cmplt(Vec2::ONE).all();
                is_on.then(|| Vec2::new(u0 + (u1 - u0) * part.x, v0 + (v1 - v0) * part.y))
            })
    }

    /// The same, by the quads of a batch and what `sprite_blit_batched` makes of them, and then out of
    /// the atlas.
    fn own_uv(list: &DrawList, batch: &Batch, point: Vec2) -> Option<Vec2> {
        let places = boxes(list, batch).into_iter().zip(uvs(list, batch));
        let quads = vertices(list, batch, 14);
        let quads = quads.chunks(4).map(|quad| &quad[0][9..]);
        let quads: Vec<_> = places.zip(quads).collect();
        quads
            .iter()
            .rev()
            .find_map(|(([x, y, width, height], [u0, v0, u1, v1]), wrap)| {
                let part = (point - Vec2::new(*x, *y)) / Vec2::new(*width, *height);
                let is_on = part.cmpge(Vec2::ZERO).all() && part.cmplt(Vec2::ONE).all();
                let (from, to) = (Vec2::new(wrap[0], wrap[1]), Vec2::new(wrap[2], wrap[3]));
                let uv = Vec2::new(u0 + (u1 - u0) * part.x, v0 + (v1 - v0) * part.y);
                let uv = from + ((uv - from) / (to - from)).fract_gl() * (to - from);
                is_on.then(|| (uv - Vec2::new(0.25, 0.5)) / 0.25)
            })
    }

    #[test]
    fn repeating_in_the_shader_shows_what_a_quad_for_each_tile_does() {
        let own = Size::of(20, 12);
        let wide = [3, 2, 5, 4];
        let nine = SpriteScaling::NineSlice {
            size: own,
            border: wide,
        };
        let exact = [20.0, 12.0];
        for [width, height] in [
            [60.0, 40.0],
            exact,
            [7.0, 5.0],
            [33.5, 12.0],
            [20.0, 90.25],
            [4.0, 90.0],
        ] {
            let at = [2.0, 3.0, width, height];
            let mut tiled = Vec::new();
            java_tiles(&mut tiled, exact, at, [0.0, 0.0, 20.0, 12.0]);
            let sliced = java_nine_slice(exact, [3.0, 2.0, 5.0, 4.0], at);
            for (scaling, java) in [(SpriteScaling::Tile(own), tiled), (nine, sliced)] {
                let list = draw_at(
                    &atlas(scaling),
                    &texture("vanilla-sprite(a:button)"),
                    at,
                    FrameInput::default(),
                );
                let batch = only(&list);
                assert!(boxes(&list, batch).len() <= 9);
                let mut shown = 0;
                for (row, column) in
                    (0..100).flat_map(|row| (0..70).map(move |column| (row, column)))
                {
                    // Off the edges, where which side a point is on is up to rounding.
                    let point = Vec2::new(column as f32 + 0.37, row as f32 + 0.37);
                    let (ours, theirs) = (own_uv(&list, batch, point), java_uv(&java, point));
                    assert_eq!(
                        ours.is_some(),
                        theirs.is_some(),
                        "{point} {scaling:?} {at:?}"
                    );
                    if let (Some(ours), Some(theirs)) = (ours, theirs) {
                        shown += 1;
                        assert!(
                            ours.abs_diff_eq(theirs, 1e-3),
                            "{point} {ours} {theirs} {scaling:?} {at:?}"
                        );
                    }
                }
                assert!(shown >= 16, "{shown}");
            }
        }
    }

    #[test]
    fn a_stretched_sprite_is_an_image_and_a_tile_of_a_pixel_is_still_one_quad() {
        let draw = |scaling, at| {
            draw_at(
                &atlas(scaling),
                &texture("vanilla-sprite(a:button)"),
                at,
                FrameInput::default(),
            )
        };
        let list = draw(SpriteScaling::Stretch, [0.0, 0.0, 50.0, 50.0]);
        assert_eq!(outline(&list), ["image a:atlas.png"]);
        assert_eq!(uvs(&list, only(&list)), [[0.25, 0.5, 0.5, 0.75]]);
        let list = draw(SpriteScaling::Tile(Size::of(1, 1)), [0.0, 0.0, 3e9, 3e9]);
        assert_eq!(only(&list).vertex_count, 4);
        let list = draw_at(
            &host(),
            &texture("vanilla-sprite(a:gone)"),
            [0.0, 0.0, 9.0, 9.0],
            FrameInput::default(),
        );
        assert_eq!(outline(&list), ["image minecraft:missingno"]);
    }

    #[test]
    fn a_scaling_reads_as_minecraft_writes_it() {
        let parse = |scaling: Value| SpriteScaling::parse(&json!({"gui": {"scaling": scaling}}));
        assert_eq!(
            SpriteScaling::parse(&json!({})),
            Some(SpriteScaling::Stretch)
        );
        assert_eq!(
            parse(json!({"type": "stretch"})),
            Some(SpriteScaling::Stretch)
        );
        let tile = json!({"type": "tile", "width": 3, "height": 4});
        assert_eq!(parse(tile), Some(SpriteScaling::Tile(Size::of(3, 4))));
        let size = Size::of(20, 10);
        let nine = |border: Value| {
            parse(json!({"type": "nine_slice", "width": 20, "height": 10, "border": border}))
        };
        let border = [3; 4];
        assert_eq!(
            nine(json!(3)),
            Some(SpriteScaling::NineSlice { size, border })
        );
        let border = [1, 2, 3, 4];
        assert_eq!(
            nine(json!({"left": 1, "top": 2, "right": 3, "bottom": 4})),
            Some(SpriteScaling::NineSlice { size, border })
        );
        // Nothing would be left between them.
        assert_eq!(
            [
                nine(json!(5)),
                nine(json!(-1)),
                nine(json!(i32::MAX)),
                nine(json!({"left": 1}))
            ],
            [None; 4]
        );
        for bad in [
            json!({"type": "tile", "width": 0, "height": 4}),
            json!({"type": "tile"}),
            json!({"type": "other"}),
            json!(3),
        ] {
            assert_eq!(parse(bad), None);
        }
    }

    #[test]
    fn images_and_sprites_are_read_from_the_assets() {
        let dir = std::env::temp_dir().join(format!("ldlib2-texture-{}", std::process::id()));
        let _scope = Scope::new(|| {
            let _ = fs::remove_dir_all(&dir);
        });
        let write = |path: &str, content: &[u8]| {
            let file = dir.join("pack/demo/textures").join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, content).unwrap();
        };
        let png = [
            &b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\x01\x02\0\0\0\x03"[..],
            b"\x08\x06",
        ]
        .concat();
        write("a.png", &png);
        write("short.png", &png[..20]);
        write("text.png", b"this is certainly not the header of a png");
        write("gui/sprites/button.png", &png);
        write(
            "gui/sprites/button.png.mcmeta",
            br#"{"gui": {"scaling": {"type": "tile", "width": 5, "height": 6}}}"#,
        );
        write("gui/sprites/plain.png", &png);
        write("gui/sprites/broken.png", &png);
        write("gui/sprites/broken.png.mcmeta", b"{");
        let layer = AssetLayer {
            root: dir.join("pack"),
            source: "pack".to_owned(),
        };
        let images = AssetImages::new(AssetFiles {
            mounts: AssetMounts::new(&dir.join("game")),
            packs: PackAssets::new([layer]),
        });
        let size = |location: &str| images.image_size(location);
        assert_eq!(size("demo:textures/a.png"), Some(Size::of(258, 3)));
        for bad in [
            "demo:textures/short.png",
            "demo:textures/text.png",
            "demo:textures/b.png",
            "a.png",
            "demo:../a.png",
        ] {
            assert_eq!(size(bad), None, "{bad}");
        }
        let scaling = |location: &str| images.atlas_sprite(location).map(|sprite| sprite.scaling);
        assert_eq!(
            scaling("demo:button"),
            Some(SpriteScaling::Tile(Size::of(5, 6)))
        );
        assert_eq!(scaling("demo:plain"), Some(SpriteScaling::Stretch));
        assert_eq!(scaling("demo:broken"), Some(SpriteScaling::Stretch));
        assert_eq!(scaling("demo:gone"), None);
        // Looked at once.
        fs::remove_dir_all(dir.join("pack")).unwrap();
        assert_eq!(size("demo:textures/a.png"), Some(Size::of(258, 3)));
        assert_eq!(
            scaling("demo:button"),
            Some(SpriteScaling::Tile(Size::of(5, 6)))
        );
    }

    #[test]
    fn a_file_in_an_assets_folder_has_a_location() {
        assert_eq!(
            texture_location("C:\\game\\assets\\demo\\textures\\a.png").as_deref(),
            Some("demo:textures/a.png")
        );
        for bad in ["a.png", "/assets/demo", "/assets/demo/My File.png"] {
            assert_eq!(texture_location(bad), None, "{bad}");
        }
        assert_eq!(
            shader_location("/assets/demo/shaders/core/gui/fbm.json").as_deref(),
            Some("demo:gui/fbm")
        );
        for bad in [
            "/assets/demo/shaders/core/fbm.vsh",
            "/assets/demo/shaders/fbm.json",
            "fbm.json",
        ] {
            assert_eq!(shader_location(bad), None, "{bad}");
        }
    }

    // ---- animation ----

    /// `updateTick`, called once in every tick from the first on.
    fn java_frames(from: u32, to: u32, animation: u32, ticks: u32) -> Vec<u32> {
        let (mut frame, mut time) = (from, 0);
        let mut shown = vec![frame];
        for _ in 1..ticks {
            if time >= animation {
                time = 0;
                frame += 1;
            } else {
                time += 1;
            }
            if frame > to || frame < from {
                frame = from;
            }
            shown.push(frame);
        }
        shown
    }

    fn sheet(from: u32, to: u32, animation: u32) -> AnimationTexture {
        AnimationTexture {
            from,
            to,
            animation,
            ..AnimationTexture::default()
        }
    }

    #[test]
    fn cells_follow_each_other_as_ticks_do() {
        for (from, to, animation) in [
            (32, 44, 1),
            (0, 0, 0),
            (5, 5, 3),
            (0, 6, 0),
            (3, 9, 6),
            (7, 2, 2),
            (0, 63, 12),
        ] {
            let sheet = sheet(from, to, animation);
            let shown: Vec<_> = (0..3000).map(|tick| sheet.frame_at(tick)).collect();
            assert_eq!(
                shown,
                java_frames(from, to, animation, 3000),
                "{from} {to} {animation}"
            );
        }
    }

    #[test]
    fn an_animation_starts_over_after_its_last_cell() {
        let sheet = sheet(2, 4, 1);
        let at = |tick| sheet.frame_at(tick);
        assert_eq!([at(0), at(5), at(6), at(6_000_000_000)], [2, 4, 2, 2]);
        let whole = self::sheet(0, u32::MAX, u32::MAX);
        assert_eq!(whole.frame_at(0), 0);
        whole.frame_at(u64::MAX);
    }

    #[test]
    fn a_cell_is_a_square_of_the_sheet() {
        let draw = |sheet: &AnimationTexture, tick| {
            let input = FrameInput {
                tick,
                ..FrameInput::default()
            };
            draw_at(&host(), sheet, [0.0, 0.0, 10.0, 10.0], input)
        };
        let list = draw(&sheet(10, 12, 0), 1);
        assert_eq!(outline(&list), ["image ldlib2:textures/gui/particles.png"]);
        // The eleventh of eight in a row.
        assert_eq!(uvs(&list, only(&list)), [[0.375, 0.125, 0.5, 0.25]]);
        let single = AnimationTexture {
            cell_size: 1,
            color: 0xff00_ff00_u32 as i32,
            ..sheet(0, 0, 0)
        };
        for tick in [0, 1, 99] {
            let list = draw(&single, tick);
            assert_eq!(uvs(&list, only(&list)), [[0.0, 0.0, 1.0, 1.0]]);
            assert_eq!(
                vertices(&list, only(&list), 9)[0][5..],
                [0.0, 1.0, 0.0, 1.0]
            );
        }
        let none = AnimationTexture {
            cell_size: 0,
            ..single
        };
        assert_eq!(
            uvs(&draw(&none, 0), only(&draw(&none, 0))),
            [[0.0, 0.0, 1.0, 1.0]]
        );
    }

    #[test]
    fn stacks_take_turns_of_a_second() {
        let items = |ids: &[&str]| {
            let stacks = ids.iter().map(|id| ItemStack::of(*id, 1)).collect();
            StackTexture::new(Stacks::Items(stacks))
        };
        let shown = |texture: &StackTexture, tick| {
            let input = FrameInput {
                tick,
                ..FrameInput::default()
            };
            outline(&draw_at(&host(), texture, [0.0, 0.0, 16.0, 16.0], input)).concat()
        };
        let three = items(&["a:a", "minecraft:air", "a:c"]);
        let at = [0, 19, 20, 40, 59, 60].map(|tick| shown(&three, tick));
        assert_eq!(
            at,
            [
                "item a:a", "item a:a", "", "item a:c", "item a:c", "item a:a"
            ]
        );
        assert_eq!(shown(&items(&[]), 0), "");
        assert_eq!(
            shown(
                &StackTexture::new(Stacks::Items(vec![ItemStack::of("a:a", 0)])),
                0
            ),
            ""
        );
        let fluid = |stack: Value| shown(&StackTexture::new(Stacks::Fluids(vec![stack])), 7);
        assert_eq!(
            fluid(json!({"id": "a:oil", "amount": 1})),
            "fluid \"a:oil\""
        );
        for empty in [
            json!(null),
            json!({"id": "a:oil", "amount": 0}),
            json!({"id": "minecraft:empty", "amount": 1}),
        ] {
            assert_eq!(fluid(empty), "");
        }
    }

    // ---- text ----

    /// `text x y` for each line that is drawn.
    fn lines(texture: &TextTexture, at: [f32; 4], input: FrameInput) -> Vec<String> {
        let list = draw_at(&host(), texture, at, input);
        let line = |step: &Step| match step {
            Step::Host(draw) => match &draw.content {
                HostContent::Text { text, position, .. } => {
                    Some(format!("{text} {} {}", position.x, position.y))
                }
                _ => None,
            },
            _ => None,
        };
        list.steps.iter().filter_map(line).collect()
    }

    #[test]
    fn text_goes_where_its_type_says() {
        let text = |kind| TextTexture {
            width: 40,
            kind,
            ..TextTexture::new("one two three")
        };
        let at = [10.0, 10.0, 61.0, 40.0];
        let away = FrameInput {
            mouse: Vec2::splat(-1.0),
            ..FrameInput::default()
        };
        let shown = |kind| lines(&text(kind), at, away);
        // Three lines of 18, 18 and 30 units, 27 high together. Halves are cut off.
        assert_eq!(
            shown(TextType::Normal),
            ["one 31 16", "two 31 25", "three 25 34"]
        );
        assert_eq!(
            shown(TextType::Left),
            ["one 10 16", "two 10 25", "three 10 34"]
        );
        assert_eq!(
            shown(TextType::Right),
            ["one 53 16", "two 53 25", "three 41 34"]
        );
        assert_eq!(shown(TextType::Hide), ["one.. 25 25"]);
        assert_eq!(shown(TextType::LeftHide), ["one.. 10 25"]);
        assert_eq!(shown(TextType::Roll), ["one 31 25"]);
        assert_eq!(shown(TextType::LeftRoll), ["one 10 25"]);
        // One that fits is left alone, whatever its type.
        let short = TextTexture {
            text: "one".to_owned(),
            ..text(TextType::RollAlways)
        };
        assert_eq!(lines(&short, at, away), ["one 31 25"]);
        assert_eq!(
            lines(&TextTexture::new("50%_off.png"), at, away),
            ["50%_off.png 7 25"]
        );
    }

    #[test]
    fn text_that_is_too_long_rolls_by_within_its_box() {
        let at = [10.0, 10.0, 60.0, 9.0];
        let text = |kind, roll_speed| TextTexture {
            width: 40,
            kind,
            roll_speed,
            ..TextTexture::new("one two three")
        };
        let input = |x: f32, millis| FrameInput {
            mouse: Vec2::new(x, 12.0),
            time: Duration::from_millis(millis),
            ..FrameInput::default()
        };
        // It goes 60 and its own 78 and 10 more, a unit in 10 milliseconds.
        let shown = |kind, x, millis| lines(&text(kind, 1.0), at, input(x, millis)).concat();
        assert_eq!(shown(TextType::RollAlways, 0.0, 0), "one two three 70 10");
        assert_eq!(shown(TextType::RollAlways, 0.0, 700), "one two three 0 10");
        assert_eq!(
            shown(TextType::RollAlways, 0.0, 1480),
            "one two three 70 10"
        );
        for kind in [
            TextType::Hide,
            TextType::Roll,
            TextType::LeftHide,
            TextType::LeftRoll,
        ] {
            assert_eq!(
                shown(kind, 10.0, 0),
                "one two three 70 10",
                "under the pointer"
            );
            assert_ne!(shown(kind, 70.0, 0), "one two three 70 10", "just past it");
        }
        let stopped = text(TextType::LeftRollAlways, 0.0);
        assert_eq!(
            lines(&stopped, at, input(0.0, 12345)),
            ["one two three -4 10"]
        );
        let list = draw_at(&host(), &stopped, at, input(0.0, 0));
        let Some(Step::Host(draw)) = list.steps.first() else {
            panic!("{:?}", list.steps);
        };
        assert_eq!(draw.scissor, Some(Rect::of_absolute(10, 10, 70, 19)));
    }

    #[test]
    fn text_has_a_background_and_needs_no_box() {
        let text = TextTexture {
            background_color: 0xff00_00ff_u32 as i32,
            ..TextTexture::new("a")
        };
        let list = draw_at(
            &host(),
            &text,
            [1.5, 1.5, 20.5, 10.5],
            FrameInput::default(),
        );
        assert_eq!(outline(&list), ["fill", "text a"]);
        assert_eq!(boxes(&list, only(&list)), [[1.0, 1.0, 20.0, 10.0]]);
        let list = draw_at(
            &host(),
            &text,
            [50.0, 50.0, 0.0, 0.0],
            FrameInput::default(),
        );
        assert_eq!(outline(&list), ["text a"]);
    }

    // ---- icons ----

    #[test]
    fn every_icon_java_has_is_there_by_name() {
        let names: std::collections::BTreeSet<_> = Icons::names().collect();
        assert_eq!(names.len(), 122);
        for name in names {
            assert!(Icons::get(name).is_some(), "{name}");
        }
        assert_eq!(Icons::get("no_such_icon"), None);
        assert_eq!(Icons::get("play"), Some(texture("icon(play)")));
        assert_eq!(
            Icons::get("down"),
            Some(texture("sprite(ldlib2:textures/gui/down.png)"))
        );
        assert_eq!(
            Icons::get("arrow_rt_lb"),
            Some(texture(
                "sprite(ldlib2:textures/gui/icon/gdp_icons.png, 214, 191, 13, 7) rotate(-45)"
            ))
        );
    }

    #[test]
    fn files_have_icons_by_suffix() {
        let mut icons = FileIcons::default();
        assert_eq!(icons.get("PNG"), texture("icon(image)"));
        assert_eq!(icons.get("lss"), texture("icon(css)"));
        assert_eq!(icons.get("txt"), texture("icon(file)"));
        icons.register(&texture("icon(node)"), &["Graph", "png"]);
        assert_eq!(
            [icons.get("graph"), icons.get("png")],
            [texture("icon(node)"), texture("icon(node)")]
        );
    }

    // ---- saving ----

    #[test]
    fn what_has_no_lss_text_is_saved_field_by_field() {
        let turned = Transform2D::parse("rotate(45deg)").unwrap();
        let sheet = AnimationTexture {
            transform: turned,
            ..sheet(1, 2, 3)
        };
        let saved = serde_json::to_value(&sheet).unwrap();
        assert_eq!(saved["imageLocation"], "ldlib2:textures/gui/particles.png");
        assert_eq!(saved["transform"], "rotate(45deg)");
        assert_eq!(
            serde_json::from_value::<AnimationTexture>(saved).unwrap(),
            sheet
        );
        let read: AnimationTexture = serde_json::from_value(json!({"to": 50})).unwrap();
        assert_eq!(read, self::sheet(32, 50, 1));

        let text = TextTexture {
            kind: TextType::LeftRollAlways,
            ..TextTexture::new("a")
        };
        let saved = serde_json::to_value(&text).unwrap();
        assert_eq!(
            (&saved["type"], &saved["transform"]),
            (&json!("LEFT_ROLL_ALWAYS"), &Value::Null)
        );
        assert_eq!(serde_json::from_value::<TextTexture>(saved).unwrap(), text);

        let stacks = StackTexture::new(Stacks::Items(vec![ItemStack::of("a:a", 2)]));
        let saved = serde_json::to_value(&stacks).unwrap();
        assert_eq!(
            saved,
            json!({"items": [{"id": "a:a", "count": 2}], "color": -1})
        );
        assert_eq!(
            serde_json::from_value::<StackTexture>(saved).unwrap(),
            stacks
        );
        let fluids: StackTexture = serde_json::from_value(json!({"fluids": []})).unwrap();
        assert_eq!(fluids, StackTexture::new(Stacks::Fluids(Vec::new())));
        assert!(serde_json::from_value::<StackTexture>(json!({"color": 1})).is_err());
    }
}
