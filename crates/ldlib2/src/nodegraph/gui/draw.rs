//! `WireElement`, `WireReroutePointElement` and `SnapGuideElement`, the halves that draw, and what
//! `GraphView` draws itself.
//!
//! [`GraphView::draw`] is a list of what is on the canvas, the backmost first, in the coordinates of the
//! screen. It has everything the canvas knows how to draw: the grid, the wires, the reroute points, the
//! guides, the box of a selection. A node, a placemat or a note is in the list as a
//! [`DrawItem::Element`]: where it is, how large, in which detail and whether it is selected. Zoomed out
//! to [`Block`](GraphViewLod::Block), a node is a box in its colour and nobody is asked for more.
//! [`GraphView::draw_all`] is the same list with what is on those in their place.
//!
//! [`paint`] hands the list to a [`GuiContext`], the renderer every UI is drawn with.
//!
//! What is outside of the view is not in the list.
//!
//! # Colours of types
//!
//! The model leaves out what colour a type has, as something only a widget wants to know. It is
//! [`GraphView::type_color`]: a colour worked out from the name, unless the graph is given another.
//!
//! # Deviations
//!
//! - The glow of a wire is a shader of Java's, `graph_wire`, that the list of materials does not have.
//!   [`paint`] draws the bright part of it as a plain line. The item says [`has_glow`](DrawItem::Line),
//!   so that a renderer with the shader can use it.
//! - The colours along a wire go by its length. Java goes by the number of points, so one that is curved
//!   at one end has most of the change there.

use glam::{Mat4, Vec2, Vec3, Vec4};
use uuid::Uuid;

use super::area::Area;
use super::canvas::{GraphView, Hit, WireTarget};
use super::scene::Scene;
use super::snap::SnapGuide;
use super::wire::{WireEnd, WirePath};
use crate::gui::ui::elements::graph_view::GraphViewLod;
use crate::gui::ui::rendering::GuiContext;
use crate::gui::ui::rendering::batch::{Material, Mesh, VertexFormat};
use crate::gui::ui::style::values::{RectShape, Texture, TextureShape};
use crate::nodegraph::graph::{ElementRef, GraphModel};
use crate::nodegraph::port::{PortDirection, PortKey};
use crate::nodegraph::types::TypeHandle;
use crate::nodegraph::wire::{WireReroutePointModel, WireSide};
use crate::utils::ColorUtils;

/// `ColorPattern`, as far as it is used here.
pub(super) const BLUE: i32 = 0xFF48_52FF_u32 as i32;
const LIGHT_BLUE: i32 = 0xFF44_AAFF_u32 as i32;
const T_LIGHT_BLUE: i32 = 0x8844_AAFF_u32 as i32;
pub(super) const WHITE: i32 = -1;

/// The body of a reroute point, its edge, and that of its dots.
const POINT_BODY: i32 = 0xFF2B_2D30_u32 as i32;
const POINT_EDGE: i32 = 0xFF7F_8084_u32 as i32;
const DOT_EDGE: i32 = 0xFF1E_1F22_u32 as i32;
/// How far the line between the two sides of a point is from its edge.
const DIVIDER_INSET: f32 = 2.5;

/// `NodeColors.DEFAULT_NODE_COLOR` — a node without a colour, where it is only a box.
const NODE_COLOR: i32 = 0xFF55_5555_u32 as i32;

/// From the middle of a wire to its edge, on the canvas: with its glow, under the pointer, and plain.
const WIRE_REACH: f32 = 4.9;
const HOVERED_WIRE_REACH: f32 = 7.7;
const PLAIN_WIRE_REACH: f32 = 3.0;
/// How much of that a line of one brightness is drawn for: up to where the glow of `graph_wire.fsh` has
/// fallen to a third.
const GLOW_CORE: f32 = 0.25;

/// `isActive()` being false — what cannot be used now is drawn as faint as this.
const FAINT: i32 = 0x77FF_FFFF;

/// Something to draw, on screen.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawItem {
    /// `drawSolidRect`.
    Fill {
        /// Where.
        area: Area,
        /// ARGB.
        color: i32,
    },
    /// `drawBorder` — a line around `area`, one unit wide.
    Border {
        /// Where.
        area: Area,
        /// ARGB.
        color: i32,
    },
    /// `SDFRectTexture` — a box with round corners and an edge.
    Rounded {
        /// Where.
        area: Area,
        /// Of all four corners.
        radius: f32,
        /// How wide the edge is.
        stroke: f32,
        /// What is in it, and its edge.
        colors: [i32; 2],
    },
    /// `drawLines` and `drawTexLines`.
    Line {
        /// From point to point.
        points: Vec<Vec2>,
        /// At its start and at its end.
        colors: [i32; 2],
        /// Half of how wide it is.
        reach: f32,
        /// Whether it fades out towards its edges.
        has_glow: bool,
    },
    /// `drawTexture`, zoomed with all there is to it: the border of a sprite as well.
    Picture {
        /// Where.
        area: Area,
        /// How large a unit of the texture is.
        scale: f32,
        /// What.
        texture: Texture,
    },
    /// `drawString` — one line.
    Text {
        /// What it says, translated.
        text: String,
        /// Its corner up left.
        position: Vec2,
        /// How high the line is.
        size: f32,
        /// ARGB.
        color: i32,
        /// `textShadow`.
        has_shadow: bool,
    },
    /// A node, a placemat or a note, for its widget to draw. A node draws its blocks and ports.
    Element {
        /// Which one.
        uid: Uuid,
        /// Where.
        area: Area,
        /// How large a unit of the canvas is.
        scale: f32,
        /// `lod`.
        lod: GraphViewLod,
        /// `isSelected`, or `isUnderRegionSelection`.
        is_selected: bool,
        /// `isHover`.
        is_hovered: bool,
    },
}

impl DrawItem {
    /// The same, when what it is on has its corner at `origin` and is drawn that much larger.
    pub fn placed(self, origin: Vec2, by: f32) -> Self {
        let at = |place: Vec2| origin + place * by;
        let around = |area: Area| Area {
            min: at(area.min),
            max: at(area.max),
        };
        match self {
            Self::Fill { area, color } => Self::Fill {
                area: around(area),
                color,
            },
            Self::Border { area, color } => Self::Border {
                area: around(area),
                color,
            },
            Self::Rounded {
                area,
                radius,
                stroke,
                colors,
            } => Self::Rounded {
                area: around(area),
                radius: radius * by,
                stroke: stroke * by,
                colors,
            },
            Self::Line {
                points,
                colors,
                reach,
                has_glow,
            } => Self::Line {
                points: points.into_iter().map(at).collect(),
                colors,
                reach: reach * by,
                has_glow,
            },
            Self::Picture {
                area,
                scale,
                texture,
            } => Self::Picture {
                area: around(area),
                scale: scale * by,
                texture,
            },
            Self::Text {
                text,
                position,
                size,
                color,
                has_shadow,
            } => Self::Text {
                text,
                position: at(position),
                size: size * by,
                color,
                has_shadow,
            },
            Self::Element {
                uid,
                area,
                scale,
                lod,
                is_selected,
                is_hovered,
            } => Self::Element {
                uid,
                area: around(area),
                scale: scale * by,
                lod,
                is_selected,
                is_hovered,
            },
        }
    }
}

impl GraphView {
    /// `TypeHandle.getTypeColor` — by the hash of its name, bright and not too strong.
    pub fn type_color(&self, data_type: &TypeHandle) -> i32 {
        if let Some(color) = self.type_colors.get(data_type) {
            return *color;
        }
        let name = data_type.identification().encode_utf16();
        let hash = name.fold(0x811C_9DC5_u32, |hash, unit| {
            (hash ^ u32::from(unit)).wrapping_mul(0x0100_0193)
        });
        let hue = f64::from(hash) / (f64::from(u32::MAX) + 1.0);
        let [red, green, blue] = ColorUtils::hsl_to_rgb(&[hue, 0.75, 0.68]);
        ColorUtils::color_d(1.0, red, green, blue)
    }

    fn port_color(&self, graph: &GraphModel, port: &PortKey) -> i32 {
        let port = graph.port(port);
        port.map_or(WHITE, |port| self.type_color(&port.data_type))
    }

    /// `drawContents` — everything on the canvas, the backmost first.
    pub fn draw(&self, graph: &GraphModel) -> Vec<DrawItem> {
        let mut frame = Frame {
            view: self,
            graph,
            scene: self.scene(graph),
            lod: self.viewport.lod(),
            hovered: self.hovered(graph),
            items: Vec::new(),
        };
        let grid = self.viewport.grid().into_iter();
        frame
            .items
            .extend(grid.map(|(area, color)| DrawItem::Fill { area, color }));
        let stacked = self.stacked(graph);
        let is_mat = |uid: &&Uuid| matches!(graph.element(**uid), Some(ElementRef::Placemat(_)));
        let (mats, others) = stacked.split_at(stacked.iter().take_while(is_mat).count());
        let is_point = |uid: &&Uuid| graph.reroute_point(**uid).is_some();
        let (points, others) = others.split_at(others.iter().take_while(is_point).count());
        mats.iter().for_each(|uid| frame.add_element(*uid));
        graph.wires().for_each(|wire| frame.add_wire(wire.uid));
        points.iter().for_each(|uid| frame.add_point(*uid));
        frame.add_dragged_wire();
        others.iter().for_each(|uid| frame.add_element(*uid));
        frame.add_guides();
        frame.add_region();
        frame.items
    }
}

/// `NodeColors.resolve` — the colour of a node that is only a box. There is nothing behind it to be seen
/// through.
pub(super) fn node_color(graph: &GraphModel, node: Uuid) -> i32 {
    let color = graph.node(node).and_then(|node| node.settings.color);
    let color = color.filter(|color| ColorUtils::alpha_i(*color) != 0);
    color.map_or(NODE_COLOR, |color| color | 0xFF00_0000_u32 as i32)
}

struct Frame<'a> {
    view: &'a GraphView,
    graph: &'a GraphModel,
    scene: Scene<'a>,
    lod: GraphViewLod,
    hovered: Option<Hit>,
    items: Vec<DrawItem>,
}

impl Frame<'_> {
    fn on_screen(&self, area: Area) -> Area {
        let viewport = &self.view.viewport;
        Area {
            min: viewport.to_screen(area.min),
            max: viewport.to_screen(area.max),
        }
    }

    fn is_seen(&self, area: Area) -> bool {
        self.view.viewport.visible().overlaps(area)
    }

    fn is_hovered(&self, uid: Uuid) -> bool {
        self.hovered
            .as_ref()
            .is_some_and(|hit| hit.element() == uid)
    }

    fn add_element(&mut self, uid: Uuid) {
        let Some(area) = self.scene.area(uid).filter(|area| self.is_seen(*area)) else {
            return;
        };
        let area = self.on_screen(area);
        if self.lod == GraphViewLod::Block && self.graph.node(uid).is_some() {
            let color = node_color(self.graph, uid);
            return self.items.push(DrawItem::Fill { area, color });
        }
        self.items.push(DrawItem::Element {
            uid,
            area,
            scale: self.view.viewport.scale(),
            lod: self.lod,
            is_selected: self.view.is_selected(self.graph, uid),
            is_hovered: self.is_hovered(uid),
        });
    }

    /// `WireElement.drawBackgroundAdditional`.
    fn add_wire(&mut self, uid: Uuid) {
        if self.lod == GraphViewLod::Block {
            return;
        }
        let path = self.scene.wire_path(uid);
        let path = path.filter(|path| self.is_seen(path.bounds().grown(HOVERED_WIRE_REACH)));
        let (Some(path), Some(wire)) = (path, self.graph.wire(uid)) else {
            return;
        };
        let colors = if self.view.is_selected(self.graph, uid) {
            [BLUE; 2]
        } else {
            [&wire.from, &wire.to].map(|port| self.view.port_color(self.graph, port))
        };
        // While one is being drawn, the others are in the way.
        let is_faint = self.view.wire_drag().is_some();
        let colors = colors.map(|color| if is_faint { color & FAINT } else { color });
        let reach = if self.is_hovered(uid) {
            HOVERED_WIRE_REACH
        } else {
            WIRE_REACH
        };
        self.add_path(&path, colors, reach, self.lod);
    }

    fn add_path(&mut self, path: &WirePath, colors: [i32; 2], reach: f32, lod: GraphViewLod) {
        let viewport = &self.view.viewport;
        let is_plain = lod == GraphViewLod::Simplified;
        let points = path.drawn(is_plain).into_iter();
        let reach = if is_plain { PLAIN_WIRE_REACH } else { reach };
        self.items.push(DrawItem::Line {
            points: points.map(|point| viewport.to_screen(point)).collect(),
            colors,
            reach: reach * viewport.scale(),
            has_glow: !is_plain,
        });
    }

    /// The wire on the pointer, from what it hangs from to the pointer, or to what that is over. There it
    /// is as bright as any other.
    fn add_dragged_wire(&mut self) {
        let Some((drag, pointer)) = self.view.wire_drag() else {
            return;
        };
        let held = &drag.end.port;
        let port_end = |port: &PortKey| self.scene.wire_end(port);
        let loose = match &drag.target {
            Some(WireTarget::Port(port)) => port_end(port),
            Some(WireTarget::Point(point)) => self.scene.dots(*point).map(|dots| {
                let side = usize::from(held.direction == PortDirection::Input);
                WireEnd::loose(dots[side])
            }),
            None => None,
        };
        let loose = loose.unwrap_or(WireEnd::loose(pointer));
        let Some(own) = port_end(held) else {
            return;
        };
        let dots = match drag.end.point {
            // A new branch shares the way up to the point,
            Some((point, WireSide::From)) => self.scene.dots_up_to(Some(point)),
            // and another source has a way of its own.
            Some((point, WireSide::To)) => self.scene.dots(point).into_iter().collect(),
            None => Vec::new(),
        };
        let (from, to) = match held.direction {
            PortDirection::Output => (own, loose),
            PortDirection::Input => (loose, own),
        };
        let path = WirePath::new(self.scene.style, from, to, &dots);
        let color = self.view.port_color(self.graph, held);
        let color = if drag.target.is_some() {
            color
        } else {
            color & FAINT
        };
        self.add_path(&path, [color; 2], WIRE_REACH, GraphViewLod::Full);
    }

    /// `WireReroutePointElement.drawBackgroundAdditional` and `dotTexture`.
    fn add_point(&mut self, uid: Uuid) {
        let area = self.scene.area(uid).filter(|area| self.is_seen(*area));
        let (Some(area), Some(dots)) = (area, self.scene.dots(uid)) else {
            return;
        };
        if self.lod == GraphViewLod::Block {
            return;
        }
        let scale = self.view.viewport.scale();
        let edge = if self.view.is_selected(self.graph, uid) {
            BLUE
        } else if self.is_hovered(uid) {
            WHITE
        } else {
            POINT_EDGE
        };
        self.items.push(DrawItem::Rounded {
            area: self.on_screen(area),
            radius: WireReroutePointModel::SIZE.y / 2.0 * scale,
            stroke: scale,
            colors: [POINT_BODY, edge],
        });
        if self.lod != GraphViewLod::Full {
            return;
        }
        let x = area.center().x;
        let divider = [area.min.y + DIVIDER_INSET, area.max.y - DIVIDER_INSET];
        self.add_line(divider.map(|y| Vec2::new(x, y)), edge, scale);
        let source = self.graph.reroute_source(uid);
        let color = source.map_or(WHITE, |port| self.view.port_color(self.graph, port));
        for (dot, side) in dots.into_iter().zip([WireSide::To, WireSide::From]) {
            let is_hovered = self.hovered == Some(Hit::Dot(uid, side));
            let half = WireReroutePointModel::DOT_SIZE / 2.0;
            let dot = Area { min: dot, max: dot }.grown(half);
            self.items.push(DrawItem::Rounded {
                area: self.on_screen(dot),
                radius: half * scale,
                stroke: scale,
                colors: [color, if is_hovered { WHITE } else { DOT_EDGE }],
            });
        }
    }

    /// A plain line between two places on the canvas, that `reach` wide to each side on screen.
    fn add_line(&mut self, ends: [Vec2; 2], color: i32, reach: f32) {
        let ends = ends.map(|end| self.view.viewport.to_screen(end));
        self.items.push(DrawItem::Line {
            points: ends.to_vec(),
            colors: [color; 2],
            reach,
            has_glow: false,
        });
    }

    /// `SnapGuideElement.drawBackgroundAdditional`. As wide at every zoom: it is a measurement, and not
    /// something on the canvas.
    fn add_guides(&mut self) {
        let cap = SnapGuide::CAP / self.view.viewport.scale();
        for guide in self.view.guides() {
            for line in guide.lines(cap) {
                self.add_line(line, SnapGuide::COLOR, SnapGuide::WIDTH / 2.0);
            }
        }
    }

    fn add_region(&mut self) {
        if let Some(region) = self.view.region() {
            self.items.push(DrawItem::Rounded {
                area: self.on_screen(region),
                radius: 0.0,
                stroke: 0.5,
                colors: [T_LIGHT_BLUE, LIGHT_BLUE],
            });
        }
    }
}

/// Draws the items where the pose of `context` has the screen. `element` draws the nodes and the like.
pub fn paint<'a>(
    context: &mut GuiContext<'a>,
    items: &[DrawItem],
    element: &mut dyn FnMut(&mut GuiContext<'a>, &DrawItem),
) {
    for item in items {
        match item {
            DrawItem::Fill { area, color } => {
                context.draw_texture(&Texture::fill(*color), area.min, area.size());
            }
            DrawItem::Border { area, color } => {
                let border = Texture {
                    shape: TextureShape::Border(1),
                    ..Texture::fill(*color)
                };
                context.draw_texture(&border, area.min, area.size());
            }
            DrawItem::Rounded {
                area,
                radius,
                stroke,
                colors: [fill, edge],
            } => {
                let shape = RectShape {
                    radius: Vec4::splat(*radius),
                    stroke: *stroke,
                    border_color: *edge,
                    ..RectShape::default()
                };
                let rounded = Texture {
                    shape: TextureShape::Sdf(shape),
                    ..Texture::fill(*fill)
                };
                context.draw_texture(&rounded, area.min, area.size());
            }
            DrawItem::Line {
                points,
                colors,
                reach,
                has_glow,
            } => {
                let reach = if *has_glow { reach * GLOW_CORE } else { *reach };
                context.draw_mesh(Material::Fill, strip(points, *colors, reach));
            }
            DrawItem::Picture {
                area,
                scale,
                texture,
            } => zoomed(context, area.min, *scale, |context| {
                context.draw_texture(texture, Vec2::ZERO, area.size() / *scale);
            }),
            DrawItem::Text {
                text,
                position,
                size,
                color,
                has_shadow,
            } => {
                let scale = size / context.host.line_height();
                zoomed(context, *position, scale, |context| {
                    context.draw_text(text, Vec2::ZERO, *color, *has_shadow);
                });
            }
            DrawItem::Element { .. } => element(context, item),
        }
    }
}

/// Draws something with its corner at `at`, that much larger. Nothing, when that is no size.
fn zoomed<'a>(
    context: &mut GuiContext<'a>,
    at: Vec2,
    scale: f32,
    draw: impl FnOnce(&mut GuiContext<'a>),
) {
    if !(scale.is_finite() && scale > 0.0) {
        return;
    }
    let pose = Mat4::from_translation(at.extend(0.0));
    context.pose_stack().push();
    context
        .pose_stack()
        .mul(pose * Mat4::from_scale(Vec3::new(scale, scale, 1.0)));
    draw(context);
    context.pose_stack().pop();
}

/// `RenderBufferUtils.drawColorLines` — a box along each piece, by itself, so that none is turned over
/// where the line has a sharp corner.
fn strip(points: &[Vec2], colors: [i32; 2], reach: f32) -> Mesh {
    let [first, last] = colors.map(ColorUtils::to_vec4);
    let whole: f32 = points
        .windows(2)
        .map(|ends| ends[0].distance(ends[1]))
        .sum();
    let mut mesh = Mesh::new(VertexFormat::Plain);
    let mut passed = 0.0;
    for ends in points.windows(2) {
        let (from, to) = (ends[0], ends[1]);
        let Some(along) = (to - from).try_normalize() else {
            continue;
        };
        let side = along.perp() * reach;
        let color = |passed: f32| first.lerp(last, passed / whole).to_array();
        let start = color(passed);
        passed += from.distance(to);
        let end = color(passed);
        let mut corner = |at: Vec2, color: &[f32]| mesh.vertex(at, Vec2::ZERO, color);
        let [a, b] = [from + side, from - side].map(|at| corner(at, &start));
        let [c, d] = [to - side, to + side].map(|at| corner(at, &end));
        mesh.triangle([a, d, c]);
        mesh.triangle([c, b, a]);
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::rendering::FrameInput;
    use crate::gui::ui::rendering::batch::Step;
    use crate::gui::ui::rendering::fixture::{TestHost, drawn, outline, vertices};

    #[test]
    fn every_item_reaches_the_renderer() {
        let area = Area::new(Vec2::splat(10.0), Vec2::splat(30.0));
        let color = WHITE;
        let line = DrawItem::Line {
            points: vec![Vec2::splat(50.0), Vec2::new(90.0, 50.0), Vec2::splat(90.0)],
            colors: [WHITE, 0xFF00_0000_u32 as i32],
            reach: 8.0,
            has_glow: true,
        };
        let uid = Uuid::new_v4();
        let items = [
            DrawItem::Fill { area, color },
            DrawItem::Element {
                uid,
                area,
                scale: 1.0,
                lod: GraphViewLod::Full,
                is_selected: false,
                is_hovered: false,
            },
            DrawItem::Rounded {
                area,
                radius: 4.0,
                stroke: 1.0,
                colors: [WHITE; 2],
            },
            line,
            DrawItem::Border { area, color },
        ];
        let mut asked = Vec::new();
        let list = drawn(&TestHost::default(), FrameInput::default(), |context| {
            paint(context, &items, &mut |context, item| {
                asked.push(item.clone());
                context.draw_text("node", Vec2::splat(12.0), WHITE, false);
            });
        });
        assert_eq!(asked, items[1..2]);
        assert_eq!(outline(&list), ["fill", "text node", "sdf", "fill"]);
        // The line is nowhere near the text, and so among the boxes before it.
        let Some(Step::Draw(batch)) = list.steps.first() else {
            panic!("{:?}", list.steps);
        };
        // A box for each piece of the line, a quarter as wide as its glow, and fading as it goes.
        let corners = vertices(&list, batch, 6);
        let line: Vec<_> = corners.iter().filter(|vertex| vertex[0] > 45.0).collect();
        assert_eq!(line.len(), 8);
        assert_eq!(line[0][..2], [50.0, 52.0]);
        assert_eq!(line[1][..2], [50.0, 48.0]);
        let red: Vec<_> = line.iter().map(|vertex| vertex[5]).collect();
        assert_eq!(red, [1.0, 1.0, 0.5, 0.5, 0.5, 0.5, 0.0, 0.0]);
    }

    #[test]
    fn text_and_pictures_are_zoomed_as_a_whole() {
        let text = |size| DrawItem::Text {
            text: "node".into(),
            position: Vec2::new(10.0, 20.0),
            size,
            color: WHITE,
            has_shadow: false,
        };
        let sprite = Texture::parse("sprite(a:b, 0, 0, 16, 16, 5, 5, 5, 5)").unwrap();
        let picture = |scale| DrawItem::Picture {
            area: Area::new(Vec2::splat(40.0), Vec2::splat(60.0)),
            scale,
            texture: sprite.clone(),
        };
        // Twice as high as the font, and a sprite in twice its size. No size is not drawn.
        let items = [text(18.0), picture(2.0), text(0.0), picture(f32::NAN)];
        let mut host = TestHost::default();
        host.images.insert("a:b", crate::math::Size::of(16, 16));
        let list = drawn(&host, FrameInput::default(), |context| {
            paint(context, &items, &mut |_, _| {});
        });
        let [Step::Host(node), Step::Draw(batch)] = &list.steps[..] else {
            panic!("{:?}", outline(&list));
        };
        let corner = node.pose.project_point3(Vec3::ZERO).truncate();
        let far = node.pose.project_point3(Vec3::X).truncate();
        assert_eq!((corner, far.x), (Vec2::new(10.0, 20.0), 12.0));
        let across: Vec<_> = vertices(&list, batch, 1).concat();
        let has = |x: f32| across.iter().any(|at| (at - x).abs() < 1e-3);
        assert!(has(40.0) && has(100.0), "{across:?}");
        assert!(has(50.0) && has(90.0), "its border as well: {across:?}");

        let twice = text(9.0).placed(Vec2::ONE, 2.0).placed(Vec2::ONE, 2.0);
        let DrawItem::Text { position, size, .. } = twice else {
            panic!("{twice:?}");
        };
        assert_eq!((position, size), (Vec2::new(43.0, 83.0), 36.0));
    }

    #[test]
    fn a_line_that_goes_nowhere_has_no_boxes() {
        for points in [vec![], vec![Vec2::ONE], vec![Vec2::ONE; 3]] {
            assert_eq!(strip(&points, [WHITE; 2], 1.0).vertex_count(), 0);
        }
    }
}
