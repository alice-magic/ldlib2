//! `UIDrawBatcher.replay` — draws a [`ClientFrame`] with the game's [`DrawContext`].
//!
//! The library ends in buffers and shaders for a device, and a mod has no device: it has triangles with a colour
//! in each corner, a clip and the game's text. That is enough for these, and [`frame`] names the others:
//!
//! | Of the library | Here |
//! |---|---|
//! | [`Material::Fill`] | its triangles |
//! | [`Material::Sdf`] | triangles as well: see [`rounded`] |
//! | [`Material::Image`] | [`DrawContext::sprite`], one call per quad: see [`sprite_quads`] |
//! | [`HostContent::Text`] | [`DrawContext::text_scaled`], in the game's font. It cannot be turned, nor be bold |
//! | the scissor box | [`DrawContext::push_clip`] |

use std::collections::BTreeSet;
use std::f32::consts::FRAC_PI_2;

use glam::{Vec2, Vec4};
use ldlib2::client::ClientFrame;
use ldlib2::gui::ui::rendering::batch::{
    Batch, DrawList, HostContent, HostDraw, Material, Step, VertexFormat,
};
use ldlib2::math::Rect;
use mod_api::{DrawContext, GuiVertex};

use crate::host::GameHost;

type Triangle = [GuiVertex; 3];
/// One sprite quad: which part of the image, where it goes, and what colour it is.
struct SpriteQuad {
    /// `[x, y, w, h]` in the sprite's own pixels.
    src: [f32; 4],
    /// `[x, y, w, h]` in GUI units.
    dst: [f32; 4],
    /// ARGB, the colour every corner of the batch carries.
    tint: u32,
}

/// How many straight lines a round corner is.
const CORNER_SEGMENTS: usize = 6;
/// How far an edge fades out to each side, in pixels, as `fwidth` has it in `sdf_rect_batched.fsh`.
const FADE: f32 = 0.5;

/// Draws a frame. Returns what of it could not be, by name. `host` is where an image's sheet is read
/// from — see [`GameHost::read_sheets`].
pub fn frame(
    frame: &ClientFrame,
    host: &GameHost,
    scale: f32,
    to: &mut dyn DrawContext,
) -> BTreeSet<&'static str> {
    let mut missing = BTreeSet::new();
    if !frame.uploads.is_empty() {
        missing.insert("glyph images");
    }
    if !frame.scenes.is_empty() {
        missing.insert("scene");
    }
    for step in &frame.list.steps {
        match step {
            Step::Draw(batch) => {
                // An image is drawn one quad at a time: `DrawContext::sprite` takes a part of a sprite
                // and a box to stretch it into, and the library has already cut it into nine.
                let Material::Image(location) = &batch.material else {
                    match triangles(&frame.list, batch, scale) {
                        Some(triangles) => {
                            clipped(batch.scissor, scale, to, |to| to.triangles(&triangles))
                        }
                        None => {
                            missing.insert(batch.material.name());
                        }
                    }
                    continue;
                };
                let Some(sheet) = host.sheet(location) else {
                    missing.insert(batch.material.name());
                    continue;
                };
                let quads = sprite_quads(&frame.list, batch, sheet.size);
                if quads.is_empty() {
                    missing.insert(batch.material.name());
                    continue;
                }
                let name = sheet.name;
                clipped(batch.scissor, scale, to, |to| {
                    for quad in &quads {
                        to.sprite(&name, quad.src, quad.dst, Some(quad.tint));
                    }
                });
            }
            Step::Host(draw) => {
                if !text(draw, scale, to) {
                    missing.insert("item or fluid");
                }
            }
            Step::Target { .. } => {
                missing.insert("layer");
            }
        }
    }
    missing
}

/// The quads of an image batch, each its own part of the image and its own box. A batch is many quads of
/// one image — a nine-sliced sprite is up to nine — so each is read on its own: the corners come in the
/// order [`Mesh::quad`](ldlib2::gui::ui::rendering::batch::Mesh::quad) writes them, turned by whatever
/// pose the element had, so the box is the corners' bounds and not corner zero.
fn sprite_quads(list: &DrawList, batch: &Batch, size: [u32; 2]) -> Vec<SpriteQuad> {
    let stride = VertexFormat::Plain.stride();
    let vertices = list.vertices(VertexFormat::Plain);
    let own = &vertices[batch.base_vertex * stride..][..batch.vertex_count * stride];
    // Six indices to a quad, as `Mesh::quad` writes them.
    let indices = list.indices[batch.indices.clone()].as_chunks::<6>().0;
    let (width, height) = (size[0] as f32, size[1] as f32);
    indices
        .iter()
        .map(|quad| {
            let corners = quad
                .iter()
                .map(|index| {
                    let vertex = &own[usize::from(*index) * stride..];
                    (
                        Vec2::from_slice(vertex),
                        Vec2::from_slice(&vertex[3..5]),
                        Vec4::from_slice(&vertex[5..9]),
                    )
                })
                .collect::<Vec<_>>();
            // The box is the corners' bounds, not corner zero: a pose can turn the quad, and then the
            // first index is no longer its up left. Every corner of one image batch carries one colour,
            // so the first is the sprite's.
            let mut position = Vec2::splat(f32::INFINITY);
            let mut uv = position;
            let mut far = Vec2::splat(f32::NEG_INFINITY);
            let mut uv_far = far;
            for &(at, texture, _) in &corners {
                position = position.min(at);
                uv = uv.min(texture);
                far = far.max(at);
                uv_far = uv_far.max(texture);
            }
            let tint = corners[0].2.to_array();
            let tint = tint.map(|part| (part.clamp(0.0, 1.0) * 255.0).round() as u8);
            SpriteQuad {
                src: [
                    uv.x * width,
                    uv.y * height,
                    (uv_far.x - uv.x) * width,
                    (uv_far.y - uv.y) * height,
                ],
                dst: [
                    position.x,
                    position.y,
                    far.x - position.x,
                    far.y - position.y,
                ],
                tint: u32::from_be_bytes(tint),
            }
        })
        .collect()
}

/// `GuiGraphics.enableScissor`, around `draw`. The box is in pixels.
fn clipped(
    scissor: Option<Rect>,
    scale: f32,
    to: &mut dyn DrawContext,
    draw: impl FnOnce(&mut dyn DrawContext),
) {
    let Some(rect) = scissor else {
        return draw(to);
    };
    let [x, y, right, down] =
        [rect.left, rect.up, rect.right, rect.down].map(|edge| edge as f32 / scale);
    // Refused only for a box that is no numbers or too many of them, and one at a time is open here.
    if to.push_clip([x, y, right - x, down - y]).is_ok() {
        draw(to);
        let _ = to.pop_clip();
    }
}

/// `GuiGraphics.drawString`. False when it is no text.
fn text(draw: &HostDraw, scale: f32, to: &mut dyn DrawContext) -> bool {
    let HostContent::Text {
        text,
        position,
        shadow,
        ..
    } = &draw.content
    else {
        return false;
    };
    let at = draw
        .pose
        .transform_point3(position.extend(0.0))
        .truncate()
        .to_array();
    let size = draw.pose.x_axis.truncate().length();
    clipped(draw.scissor, scale, to, |to| {
        to.text_scaled(text, at, draw.color as u32, *shadow, size);
    });
    true
}

/// The triangles of a batch, in GUI units. `None` for a material that takes a texture or a shader.
fn triangles(list: &DrawList, batch: &Batch, scale: f32) -> Option<Vec<Triangle>> {
    let format = batch.material.format();
    let stride = format.stride();
    let vertices = list.vertices(format);
    let own = &vertices[batch.base_vertex * stride..][..batch.vertex_count * stride];
    match batch.material {
        Material::Fill => {
            let corner = |index: &u16| {
                let vertex = &own[usize::from(*index) * stride..];
                corner(Vec2::from_slice(vertex), Vec4::from_slice(&vertex[5..]))
            };
            let indices = list.indices[batch.indices.clone()].as_chunks().0;
            let triangle = |[a, b, c]: &[u16; 3]| [corner(a), corner(b), corner(c)];
            Some(indices.iter().map(triangle).collect())
        }
        // Each is a quad, whose vertices all have the shape in them.
        Material::Sdf => Some(
            own.chunks_exact(4 * stride)
                .flat_map(|quad| rounded(&SdfBox::read(quad), scale))
                .collect(),
        ),
        _ => None,
    }
}

fn corner(at: Vec2, color: Vec4) -> GuiVertex {
    let [red, green, blue, alpha] = color
        .to_array()
        .map(|part| (part.clamp(0.0, 1.0) * 255.0).round() as u8);
    GuiVertex {
        pos: at.to_array(),
        argb: u32::from_be_bytes([alpha, red, green, blue]),
    }
}

/// What a quad of [`VertexFormat::Sdf`] says.
struct SdfBox {
    /// Where its middle is, and a step of one unit to the right and down in its own space.
    center: Vec2,
    right: Vec2,
    down: Vec2,
    half: Vec2,
    border: f32,
    /// As in the shader: down left, down right, up right, up left.
    radius: Vec4,
    fill: Vec4,
    border_color: Vec4,
}

impl SdfBox {
    /// Reads the four vertices of [`Mesh::quad`](ldlib2::gui::ui::rendering::batch::Mesh::quad): down left, down
    /// right, up right, up left.
    fn read(quad: &[f32]) -> Self {
        let stride = VertexFormat::Sdf.stride();
        let position = |index: usize| Vec2::from_slice(&quad[index * stride..]);
        let local = |index: usize| Vec2::from_slice(&quad[index * stride + 3..]);
        let (up_left, reach) = (position(3), local(1));
        Self {
            center: (up_left + position(1)) / 2.0,
            right: (position(2) - up_left) / (2.0 * reach.x),
            down: (position(0) - up_left) / (2.0 * reach.y),
            fill: Vec4::from_slice(&quad[5..]),
            border_color: Vec4::from_slice(&quad[9..]),
            radius: Vec4::from_slice(&quad[13..]),
            half: Vec2::from_slice(&quad[17..]),
            border: quad[19],
        }
    }

    /// The outline of the box made smaller by `inset`, clockwise from up left. Always as many points.
    fn outline(&self, inset: f32) -> Vec<Vec2> {
        let [down_left, down_right, up_right, up_left] = self.radius.to_array();
        let corners = [
            (Vec2::new(-1.0, -1.0), up_left, 2.0),
            (Vec2::new(1.0, -1.0), up_right, 3.0),
            (Vec2::new(1.0, 1.0), down_right, 0.0),
            (Vec2::new(-1.0, 1.0), down_left, 1.0),
        ];
        let points = corners.into_iter().flat_map(|(side, radius, quarter)| {
            // The shader does not do this, and what it draws then is no round corner.
            let radius = radius.min(self.half.min_element());
            let middle = side * (self.half - radius.max(inset)).max(Vec2::ZERO);
            let own = (radius - inset).max(0.0);
            (0..=CORNER_SEGMENTS).map(move |step| {
                let turn = quarter + step as f32 / CORNER_SEGMENTS as f32;
                middle + Vec2::from_angle(turn * FRAC_PI_2) * own
            })
        });
        points
            .map(|point| self.center + self.right * point.x + self.down * point.y)
            .collect()
    }
}

/// `sdf_rect_batched.fsh` — a box with round corners and a border, as rings of triangles from the outside in. The
/// shader fades both edges over a pixel, and here a ring as wide does it.
fn rounded(shape: &SdfBox, scale: f32) -> Vec<Triangle> {
    let unit = shape.right.length() * scale;
    if !unit.is_finite() || unit <= 0.0 {
        return Vec::new();
    }
    let fade = FADE / unit;
    let clear = |color: Vec4| color.truncate().extend(0.0);
    let has_border = shape.border > 0.0;
    let outer = if has_border {
        shape.border_color
    } else {
        shape.fill
    };
    let mut rings = vec![(-fade, clear(outer)), (fade, outer)];
    if has_border {
        rings.push(((shape.border - fade).max(fade), outer));
        rings.push((shape.border + fade, shape.fill));
    }
    let rings: Vec<_> = rings
        .into_iter()
        .map(|(inset, color)| (shape.outline(inset), color))
        .collect();
    let mut triangles = Vec::new();
    for pair in rings.windows(2) {
        let [(outside, from), (inside, to)] = pair else {
            continue;
        };
        // What cannot be seen has no colour of its own, or the edge between would be darker than either.
        let tone = |own: Vec4, other: Vec4| if own.w == 0.0 { clear(other) } else { own };
        let (from, to) = (tone(*from, *to), tone(*to, *from));
        for at in 0..outside.len() {
            let next = (at + 1) % outside.len();
            let [a, b] = [outside[at], outside[next]].map(|point| corner(point, from));
            let [c, d] = [inside[at], inside[next]].map(|point| corner(point, to));
            triangles.extend([[a, b, c], [b, d, c]]);
        }
    }
    if let Some((edge, color)) = rings.last() {
        let middle = corner(shape.center, *color);
        let edge: Vec<_> = edge.iter().map(|point| corner(*point, *color)).collect();
        let next = edge.iter().cycle().skip(1);
        triangles.extend(edge.iter().zip(next).map(|(a, b)| [middle, *a, *b]));
    }
    // What cannot be seen need not be sent: a box that is only an outline has nothing inside.
    let is_seen = |triangle: &Triangle| triangle.iter().any(|corner| corner.argb >> 24 != 0);
    triangles.retain(is_seen);
    triangles
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(border: f32, fill: Vec4) -> SdfBox {
        SdfBox {
            center: Vec2::new(50.0, 40.0),
            right: Vec2::X,
            down: Vec2::Y,
            half: Vec2::new(20.0, 10.0),
            border,
            radius: Vec4::new(0.0, 0.0, 6.0, 6.0),
            fill,
            border_color: Vec4::new(1.0, 0.0, 0.0, 0.5),
        }
    }

    /// How opaque the triangles are together at a point. Each covers it at most once.
    fn alpha_at(triangles: &[Triangle], point: Vec2) -> f32 {
        triangles
            .iter()
            .filter_map(|triangle| {
                let [a, b, c] = triangle.map(|corner| Vec2::from_array(corner.pos));
                let area = (b - a).perp_dot(c - a);
                let parts = [(b, c), (c, a), (a, b)]
                    .map(|(from, to)| (to - from).perp_dot(point - from) / area);
                let is_in = area.abs() > 1e-6 && parts.iter().all(|part| *part > 0.0);
                let alphas = triangle.map(|corner| (corner.argb >> 24) as f32 / 255.0);
                is_in.then(|| {
                    parts
                        .iter()
                        .zip(alphas)
                        .map(|(part, own)| part * own)
                        .sum::<f32>()
                })
            })
            .sum()
    }

    #[test]
    fn a_box_is_opaque_inside_and_round_where_it_should_be() {
        let triangles = rounded(&shape(0.0, Vec4::ONE), 2.0);
        let alpha = |x: f32, y: f32| alpha_at(&triangles, Vec2::new(x, y));
        assert!((alpha(50.3, 40.2) - 1.0).abs() < 0.01);
        assert!((alpha(69.0, 40.2) - 1.0).abs() < 0.01);
        assert_eq!(alpha(71.0, 40.2), 0.0);
        // Up it is round, and down it is not.
        assert_eq!(alpha(30.7, 30.6), 0.0);
        assert!((alpha(30.7, 49.4) - 1.0).abs() < 0.01);
        // On the edge itself it is half there.
        assert!((alpha(70.0, 40.2) - 0.5).abs() < 0.05);
    }

    #[test]
    fn a_border_is_beside_what_is_inside_and_not_on_it() {
        let triangles = rounded(&shape(2.0, Vec4::ONE), 2.0);
        let alpha = |x: f32| alpha_at(&triangles, Vec2::new(x, 40.2));
        assert!((alpha(69.0) - 0.5).abs() < 0.02);
        assert!((alpha(60.0) - 1.0).abs() < 0.01);
        let outline = rounded(&shape(2.0, Vec4::ZERO), 2.0);
        assert_eq!(alpha_at(&outline, Vec2::new(60.0, 40.2)), 0.0);
        let is_red = |corner: &GuiVertex| corner.argb & 0xff_ffff == 0xff_0000;
        assert!(outline.iter().flatten().all(is_red), "its edge gets darker");
    }

    #[test]
    fn a_turned_box_is_read_back_from_its_vertices() {
        let stride = VertexFormat::Sdf.stride();
        let locals = [(-21.0, 11.0), (21.0, 11.0), (21.0, -11.0), (-21.0, -11.0)];
        let quad: Vec<f32> = locals
            .iter()
            .flat_map(|(x, y)| {
                // A quarter to the right, twice as large, and moved.
                let mut vertex = vec![100.0 - 2.0 * y, 60.0 + 2.0 * x, 0.0, *x, *y];
                vertex.extend([0.0; 8]);
                vertex.extend([1.0, 2.0, 3.0, 4.0, 20.0, 10.0, 1.5]);
                assert_eq!(vertex.len(), stride);
                vertex
            })
            .collect();
        let read = SdfBox::read(&quad);
        assert_eq!(read.center, Vec2::new(100.0, 60.0));
        assert_eq!(
            (read.right, read.down),
            (Vec2::new(0.0, 2.0), Vec2::new(-2.0, 0.0))
        );
        assert_eq!((read.half, read.border), (Vec2::new(20.0, 10.0), 1.5));
        assert_eq!(read.radius, Vec4::new(1.0, 2.0, 3.0, 4.0));
    }

    /// One vertex of [`VertexFormat::Plain`]: a position, a texture coordinate, and a colour.
    fn plain(position: [f32; 2], uv: [f32; 2]) -> Vec<f32> {
        let mut vertex = vec![position[0], position[1], 0.0, uv[0], uv[1]];
        vertex.extend([1.0; 4]);
        assert_eq!(vertex.len(), VertexFormat::Plain.stride());
        vertex
    }

    /// A batch of one image, over `vertices` and `indices`.
    fn image_batch(vertices: Vec<f32>, indices: Vec<u16>) -> (DrawList, Batch) {
        let count = vertices.len() / VertexFormat::Plain.stride();
        let list = DrawList {
            buffers: [vertices, Vec::new(), Vec::new()],
            indices,
            ..Default::default()
        };
        let batch = Batch {
            material: Material::Image("ldlib2:textures/gui/down.png".to_owned()),
            scissor: None,
            base_vertex: 0,
            vertex_count: count,
            indices: 0..list.indices.len(),
        };
        (list, batch)
    }

    #[test]
    fn an_image_becomes_a_sprite_with_its_own_part_and_box() {
        // The quad `Mesh::quad` writes for a box at (10, 20) of 30 by 40, over the quarter of an image
        // from (0.25, 0.5) to (0.75, 1.0): down left, down right, up right, up left.
        let (list, batch) = image_batch(
            [
                plain([10.0, 60.0], [0.25, 1.0]),
                plain([40.0, 60.0], [0.75, 1.0]),
                plain([40.0, 20.0], [0.75, 0.5]),
                plain([10.0, 20.0], [0.25, 0.5]),
            ]
            .concat(),
            vec![0, 1, 2, 2, 3, 0],
        );
        let quads = sprite_quads(&list, &batch, [256, 256]);
        assert_eq!(quads.len(), 1);
        // The part of the image is its texture coordinates times its size; the box is where it goes.
        assert_eq!(quads[0].src, [64.0, 128.0, 128.0, 128.0]);
        assert_eq!(quads[0].dst, [10.0, 20.0, 30.0, 40.0]);
        assert_eq!(quads[0].tint, 0xffff_ffff);
    }

    #[test]
    fn a_nine_sliced_sprite_is_each_its_own_quad() {
        // Two of the nine, side by side: a border column and the middle. Each keeps its own part.
        let (list, batch) = image_batch(
            [
                plain([0.0, 10.0], [0.0, 0.5]),
                plain([5.0, 10.0], [0.25, 0.5]),
                plain([5.0, 0.0], [0.25, 0.25]),
                plain([0.0, 0.0], [0.0, 0.25]),
                plain([5.0, 10.0], [0.25, 0.5]),
                plain([20.0, 10.0], [0.5, 0.5]),
                plain([20.0, 0.0], [0.5, 0.25]),
                plain([5.0, 0.0], [0.25, 0.25]),
            ]
            .concat(),
            vec![0, 1, 2, 2, 3, 0, 4, 5, 6, 6, 7, 4],
        );
        let quads = sprite_quads(&list, &batch, [64, 64]);
        assert_eq!(quads.len(), 2);
        assert_eq!(quads[0].src, [0.0, 16.0, 16.0, 16.0]);
        assert_eq!(quads[0].dst, [0.0, 0.0, 5.0, 10.0]);
        assert_eq!(quads[1].src, [16.0, 16.0, 16.0, 16.0]);
        assert_eq!(quads[1].dst, [5.0, 0.0, 15.0, 10.0]);
    }
}
