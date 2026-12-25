//! What is drawn in a scene besides its blocks: [`SceneItem`], and `RenderBufferUtils`, as far as the
//! handles of the gizmo are made of it.
//!
//! In Java an object writes vertices into a buffer of Minecraft's. Here it says what is there, and whoever
//! draws the scene draws that: triangles and lines of one colour, and blocks by their names. So there is no
//! class to port for each of its shapes. A cylinder, a cone, a disc and a ball are all something turned
//! around an axis, [`revolved`], and a ring is a [`tube`] around a circle.

use std::f32::consts::TAU;

use glam::{Mat4, Quat, Vec3, Vec4};

use crate::utils::data::BlockState;

/// Something to draw in the world.
#[derive(Clone, Debug, PartialEq)]
pub enum SceneItem {
    /// `renderSingleBlock`.
    Block {
        /// Which one.
        state: BlockState,
        /// From the corner of a block to where it is.
        at: Mat4,
    },
    /// A model file of the game's: what a [`Renderer`](crate::client::renderer::Renderer) puts there.
    Model {
        /// `modelLocation` — `minecraft:block/furnace`.
        location: String,
        /// From the corner of a block to where it is.
        at: Mat4,
    },
    /// Triangles, of three points each. Seen from both sides.
    Faces {
        /// Where.
        points: Vec<Vec3>,
        /// Red, green, blue and alpha.
        color: Vec4,
        /// `positionColorNoDepth` — whatever is in front of it.
        is_on_top: bool,
    },
    /// Lines, of two points each.
    Lines {
        /// Where.
        points: Vec<Vec3>,
        /// Red, green, blue and alpha.
        color: Vec4,
        /// `noDepthLines`.
        is_on_top: bool,
    },
}

impl SceneItem {
    /// The same, somewhere else: `poseStack.mulPose`.
    pub fn moved(mut self, by: Mat4) -> Self {
        match &mut self {
            Self::Block { at, .. } | Self::Model { at, .. } => *at = by * *at,
            Self::Faces { points, .. } | Self::Lines { points, .. } => {
                for point in points {
                    *point = by.transform_point3(*point);
                }
            }
        }
        self
    }
}

/// Any direction across `axis`.
pub(super) fn across(axis: Vec3) -> Vec3 {
    let other = if axis.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    other.cross(axis).normalize_or(Vec3::Z)
}

/// Two triangles between four points that go around.
pub(super) fn quad([a, b, c, d]: [Vec3; 4]) -> [Vec3; 6] {
    [a, b, c, a, c, d]
}

/// `shapeCylinder`, `shapeCone`, `shapeCircle` and `shapeSphere` — a line of points turned around `axis`:
/// how far from it each is, and how far along.
pub(super) fn revolved(outline: &[(f32, f32)], axis: Vec3, segments: usize) -> Vec<Vec3> {
    let side = across(axis);
    let at = |(reach, along): (f32, f32), step: usize| {
        let turn = Quat::from_axis_angle(axis, TAU * step as f32 / segments as f32);
        turn * side * reach + axis * along
    };
    let mut points = Vec::new();
    for pair in outline.windows(2) {
        for step in 0..segments {
            let corners = [
                at(pair[0], step),
                at(pair[0], step + 1),
                at(pair[1], step + 1),
                at(pair[1], step),
            ];
            points.extend(quad(corners));
        }
    }
    points
}

/// A part of a circle around `normal`: it starts at `start`, and goes on for `sweep`, in radians.
#[derive(Clone, Copy)]
pub(super) struct Arc {
    pub center: Vec3,
    pub normal: Vec3,
    pub start: Vec3,
    pub radius: f32,
    pub sweep: f32,
}

impl Arc {
    /// All of a circle.
    pub fn whole(center: Vec3, normal: Vec3, radius: f32) -> Self {
        Self {
            center,
            normal,
            start: across(normal),
            radius,
            sweep: TAU,
        }
    }

    /// Which way the point at a share of it is.
    pub fn way(&self, share: f32) -> Vec3 {
        Quat::from_axis_angle(self.normal, self.sweep * share) * self.start
    }

    fn at(&self, share: f32) -> Vec3 {
        self.center + self.way(share) * self.radius
    }
}

/// `shapeTorus` and `shapeTorusArc` — a tube of that radius around an arc.
pub(super) fn tube(arc: Arc, radius: f32, segments: usize, sides: usize) -> Vec<Vec3> {
    let at = |step: usize, side: usize| {
        let share = step as f32 / segments as f32;
        let (sin, cos) = (TAU * side as f32 / sides as f32).sin_cos();
        arc.at(share) + (arc.way(share) * cos + arc.normal * sin) * radius
    };
    let mut points = Vec::new();
    for step in 0..segments {
        for side in 0..sides {
            let corners = [
                at(step, side),
                at(step + 1, side),
                at(step + 1, side + 1),
                at(step, side + 1),
            ];
            points.extend(quad(corners));
        }
    }
    points
}

/// `shapeSector` — what is between an arc and its middle.
pub(super) fn sector(arc: Arc, segments: usize) -> Vec<Vec3> {
    let at = |step: usize| arc.at(step as f32 / segments as f32);
    let steps = 0..segments;
    steps
        .flat_map(|step| [arc.center, at(step), at(step + 1)])
        .collect()
}

/// `drawCubeFace` — the six sides of a box around `center`.
pub(super) fn cube(center: Vec3, half: f32) -> Vec<Vec3> {
    let mut points = Vec::new();
    for (normal, u, v) in [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (Vec3::Y, Vec3::Z, Vec3::X),
        (Vec3::Z, Vec3::X, Vec3::Y),
    ] {
        for side in [normal, -normal] {
            let corner = |a: f32, b: f32| center + (side + u * a + v * b) * half;
            let corners = [
                corner(-1.0, -1.0),
                corner(1.0, -1.0),
                corner(1.0, 1.0),
                corner(-1.0, 1.0),
            ];
            points.extend(quad(corners));
        }
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn what_is_turned_around_an_axis_is_as_far_from_it_as_the_line() {
        for axis in Vec3::AXES {
            let points = revolved(&[(0.5, 0.0), (0.5, 2.0), (0.0, 3.0)], axis, 8);
            assert_eq!(points.len(), 2 * 8 * 6);
            for point in points {
                let along = point.dot(axis);
                let reach = (point - axis * along).length();
                let expected = if along > 2.5 { 0.0 } else { 0.5 };
                assert!(is_near(reach, expected), "{point}");
            }
        }
    }

    #[test]
    fn a_tube_is_around_its_circle_and_a_sector_in_it() {
        let arc = Arc {
            sweep: 1.0,
            ..Arc::whole(Vec3::ONE, Vec3::Y, 2.0)
        };
        for point in tube(arc, 0.1, 6, 5) {
            let flat = (point - arc.center) * Vec3::new(1.0, 0.0, 1.0);
            let nearest = arc.center + flat.normalize() * 2.0;
            assert!(is_near(nearest.distance(point), 0.1), "{point}");
        }
        let points = sector(arc, 4);
        assert_eq!(
            (points.len(), points[0], points[1]),
            (12, Vec3::ONE, arc.at(0.0))
        );
        assert!(points[11].abs_diff_eq(arc.at(1.0), 1e-5));
        assert!(is_near(arc.way(0.0).angle_between(arc.way(1.0)), 1.0));
    }

    #[test]
    fn a_box_has_six_sides() {
        let points = cube(Vec3::X, 0.5);
        assert_eq!(points.len(), 36);
        assert!(
            points
                .iter()
                .all(|p| (*p - Vec3::X).abs() == Vec3::splat(0.5))
        );
        let item = SceneItem::Faces {
            points,
            color: Vec4::ONE,
            is_on_top: true,
        };
        let SceneItem::Faces { points, .. } = item.moved(Mat4::from_scale(Vec3::splat(2.0))) else {
            panic!("it is what it was");
        };
        assert!(
            points
                .iter()
                .all(|p| (*p - Vec3::X * 2.0).abs() == Vec3::ONE)
        );
    }
}
