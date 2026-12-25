//! `UIDrawBatcher.replay` — draws a [`ClientFrame`] with the game's [`DrawContext`].
//!
//! The library ends in buffers and shaders for a device, and a mod has no device: it has triangles with a colour
//! in each corner, a clip and the game's text. That is enough for these, and [`frame`] names the others:
//!
//! | Of the library | Here |
//! |---|---|
//! | [`Material::Fill`] | its triangles |
//! | [`Material::Sdf`] | triangles as well: see [`rounded`] |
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

type Triangle = [GuiVertex; 3];

/// How many straight lines a round corner is.
const CORNER_SEGMENTS: usize = 6;
/// How far an edge fades out to each side, in pixels, as `fwidth` has it in `sdf_rect_batched.fsh`.
const FADE: f32 = 0.5;

/// Draws a frame. Returns what of it could not be, by name.
pub fn frame(frame: &ClientFrame, scale: f32, to: &mut dyn DrawContext) -> BTreeSet<&'static str> {
    let mut missing = BTreeSet::new();
    if !frame.uploads.is_empty() {
        missing.insert("glyph images");
    }
    if !frame.scenes.is_empty() {
        missing.insert("scene");
    }
    for step in &frame.list.steps {
        match step {
            Step::Draw(batch) => match triangles(&frame.list, batch, scale) {
                Some(triangles) => clipped(batch.scissor, scale, to, |to| to.triangles(&triangles)),
                None => {
                    missing.insert(batch.material.name());
                }
            },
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
}
