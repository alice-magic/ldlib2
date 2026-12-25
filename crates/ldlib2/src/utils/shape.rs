//! `utils.ShapeUtils`, `utils.Builder3D` and `utils.Vector3fHelper` — rotating boxes, spelling out a
//! block of cells as text, and the vector arithmetic joml lacks.
//!
//! Minecraft's `AABB` is [`Aabb`], in `f64` as there. A `VoxelShape` is a slice of them, which is
//! what `VoxelShape.toAabbs()` hands `ShapeUtils` to work on in the first place.
//!
//! **Deviation.** Java folds the rotated boxes back together with `Shapes.or`, which merges
//! neighbours and snaps coordinates to a voxel grid. Here each box is rotated and kept, so the
//! volume is the same, the list is as long as it was, and a coordinate can be a rounding error away
//! from the round number.
//!
//! # `Vector3fHelper`
//!
//! Half of it is already in glam, and calling glam is shorter than calling a wrapper around it:
//!
//! | Java | glam |
//! |---|---|
//! | `min(v)` / `max(v)` | `v.min_element()` / `v.max_element()` |
//! | `isZero(v)` | `v == Vec3::ZERO` |
//! | `toBlockPos(v)` | `v.as_ivec3()`, which truncates towards zero just as the Java cast does |
//!
//! The rest is [`Vector3fHelper`]. joml mutates its receiver and `rotateYXY` and `project` hand that
//! same vector back; these take and return values.
//!
//! # `Builder3D`
//!
//! The Java class is abstract over its own subclass so that `aisle` can return it, and builds its
//! array reflectively from a `Class<T>`. Moving `self` through does the first and a `Vec` the second,
//! so one concrete [`Builder3D`] is left. `shallowCopy` is `clone()`.

use std::collections::HashMap;

use glam::{DVec3, EulerRot, Quat, Vec3};

use super::data::Direction;

/// `net.minecraft.world.phys.AABB`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: DVec3,
    pub max: DVec3,
}

impl Aabb {
    /// The box spanning two opposite corners, given in either order, as the Java constructor takes
    /// them.
    pub fn new(a: DVec3, b: DVec3) -> Self {
        Self {
            min: a.min(b),
            max: a.max(b),
        }
    }
}

/// `utils.ShapeUtils` — every rotation is about the centre of the block, `(0.5, 0.5, 0.5)`.
pub struct ShapeUtils;

impl ShapeUtils {
    /// `rotate(AABB, Direction)` — turns a box modelled facing north to face `facing`.
    pub fn rotate_to(aabb: Aabb, facing: Direction) -> Aabb {
        let (axis, degree) = match facing {
            Direction::North => return aabb,
            Direction::South => (Vec3::Y, 180.0),
            Direction::East => (Vec3::Y, -90.0),
            Direction::West => (Vec3::Y, 90.0),
            Direction::Up => (Vec3::X, 90.0),
            Direction::Down => (Vec3::X, -90.0),
        };
        Self::rotate(aabb, axis, degree)
    }

    /// `rotate(AABB, Vector3f, double)` — `axis` has to be a unit vector.
    ///
    /// Only the two corners are turned, as in Java, so the result bounds the rotated box at multiples
    /// of 90° and is something smaller in between. The turn is made in `f32`, also as in Java.
    pub fn rotate(aabb: Aabb, axis: Vec3, degree: f64) -> Aabb {
        let rotation = Quat::from_axis_angle(axis, degree.to_radians() as f32);
        let centre = Vec3::splat(0.5);
        let turn = |corner: DVec3| (rotation * (corner.as_vec3() - centre) + centre).as_dvec3();
        Aabb::new(turn(aabb.min), turn(aabb.max))
    }

    /// `rotate(VoxelShape, Direction)`.
    pub fn rotate_shape_to(shape: &[Aabb], facing: Direction) -> Vec<Aabb> {
        shape
            .iter()
            .map(|aabb| Self::rotate_to(*aabb, facing))
            .collect()
    }

    /// `rotate(VoxelShape, Vector3f, double)`.
    pub fn rotate_shape(shape: &[Aabb], axis: Vec3, degree: f64) -> Vec<Aabb> {
        shape
            .iter()
            .map(|aabb| Self::rotate(*aabb, axis, degree))
            .collect()
    }
}

/// `utils.Vector3fHelper` — what is left of it once glam has taken its share. See the module header.
pub struct Vector3fHelper;

impl Vector3fHelper {
    /// `rotateYXY` — about Y by `rotation.y`, then X by `rotation.x`, then Y again by `rotation.z`,
    /// in radians.
    pub fn rotate_yxy(vec: Vec3, rotation: Vec3) -> Vec3 {
        // glam lists the outermost rotation first, which is the last one applied.
        Quat::from_euler(EulerRot::YXY, rotation.z, rotation.x, rotation.y) * vec
    }

    /// `project` — the part of `a` lying along `b`. Along a zero vector that is zero, where
    /// `Vec3::project_onto` would divide by it. That also overflows for a very short `b`.
    pub fn project(a: Vec3, b: Vec3) -> Vec3 {
        let length_squared = b.length_squared();
        if length_squared == 0.0 {
            return Vec3::ZERO;
        }
        b * (a.dot(b) / length_squared)
    }

    /// `closestPointOnLine` — the point of the infinite line `line_origin + t * line_dir` nearest to
    /// the infinite line `ray_origin + s * ray_dir`.
    ///
    /// This is what lets an object dragged along a gizmo axis track the mouse exactly, whatever the
    /// foreshortening. Neither direction has to be normalised. Parallel lines are equally close
    /// everywhere, and the answer is then `ray_origin` projected onto the line.
    pub fn closest_point_on_line(
        ray_origin: Vec3,
        ray_dir: Vec3,
        line_origin: Vec3,
        line_dir: Vec3,
    ) -> Vec3 {
        const PARALLEL: f32 = 1.0e-9;
        let w0 = ray_origin - line_origin;
        let a = ray_dir.dot(ray_dir);
        let b = ray_dir.dot(line_dir);
        let c = line_dir.dot(line_dir);
        let d = ray_dir.dot(w0);
        let e = line_dir.dot(w0);
        let denominator = a * c - b * b;
        let t = if denominator.abs() < PARALLEL {
            if c < PARALLEL { 0.0 } else { e / c }
        } else {
            (a * e - b * d) / denominator
        };
        line_origin + line_dir * t
    }

    /// `signedAngle` — the angle in radians that turns `from` onto `to` about `axis`, right-handed.
    /// Both are expected to lie roughly in the plane `axis` is the normal of.
    pub fn signed_angle(from: Vec3, to: Vec3, axis: Vec3) -> f32 {
        let cross = from.cross(to);
        let angle = cross.length().atan2(from.dot(to));
        if axis.dot(cross) < 0.0 { -angle } else { angle }
    }
}

/// `utils.Builder3D` — a three-dimensional array drawn as text, one character to a cell.
///
/// Each [`aisle`](Builder3D::aisle) is one slice along Z. Its strings are the rows along Y, and the
/// characters of a string run along X.
#[derive(Clone, Debug)]
pub struct Builder3D<T> {
    aisles: Vec<Vec<String>>,
    symbols: HashMap<char, T>,
}

impl<T> Default for Builder3D<T> {
    fn default() -> Self {
        Self {
            aisles: Vec::new(),
            symbols: HashMap::new(),
        }
    }
}

impl<T: Clone> Builder3D<T> {
    /// `aisle` — adds the next slice along Z.
    pub fn aisle(mut self, rows: impl IntoIterator<Item: Into<String>>) -> Self {
        self.aisles.push(rows.into_iter().map(Into::into).collect());
        self
    }

    /// `where` — what a character stands for. Named around the Rust keyword.
    pub fn where_symbol(mut self, symbol: char, value: T) -> Self {
        self.symbols.insert(symbol, value);
        self
    }

    /// `bakeArray` — the finished array, indexed `[x][y][z]`. A character nothing was said about is
    /// `default`.
    ///
    /// The first aisle sets the size. A row that falls short of it is padded with `default`, where
    /// Java leaves `null`s, and rows past its height are ignored. `None` is every case Java throws
    /// an index error for: no aisles, no rows, an aisle missing rows, or a row that is too long.
    pub fn bake(&self, default: T) -> Option<Vec<Vec<Vec<T>>>> {
        let first = self.aisles.first()?;
        let height = first.len();
        let width = first.first()?.chars().count();

        let mut baked = vec![vec![vec![default; self.aisles.len()]; height]; width];
        for (z, aisle) in self.aisles.iter().enumerate() {
            for (y, row) in aisle.get(..height)?.iter().enumerate() {
                for (x, symbol) in row.chars().enumerate() {
                    let column = baked.get_mut(x)?;
                    if let Some(value) = self.symbols.get(&symbol) {
                        column[y][z] = value.clone();
                    }
                }
            }
        }
        Some(baked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    fn aabb(min: [f64; 3], max: [f64; 3]) -> Aabb {
        Aabb::new(min.into(), max.into())
    }

    fn assert_box(actual: Aabb, min: [f64; 3], max: [f64; 3]) {
        assert!(
            actual.min.abs_diff_eq(min.into(), 1e-6) && actual.max.abs_diff_eq(max.into(), 1e-6),
            "{actual:?} is not {min:?}..{max:?}"
        );
    }

    fn assert_vec(actual: Vec3, expected: Vec3) {
        assert!(
            actual.abs_diff_eq(expected, 1e-5),
            "{actual} is not {expected}"
        );
    }

    #[test]
    fn corners_are_sorted() {
        let sorted = aabb([1.0, 0.0, 3.0], [0.0, 2.0, 1.0]);
        assert_eq!(sorted.min, DVec3::new(0.0, 0.0, 1.0));
        assert_eq!(sorted.max, DVec3::new(1.0, 2.0, 3.0));
    }

    /// A panel against the north face, off-centre on both other axes so that a wrong sign shows.
    /// Each expectation is the panel turned by hand.
    #[test]
    fn a_north_panel_turns_to_every_face() {
        let panel = aabb([0.1, 0.2, 0.0], [0.4, 0.7, 0.25]);
        let turned = |facing| ShapeUtils::rotate_to(panel, facing);
        assert_eq!(turned(Direction::North), panel);
        assert_box(turned(Direction::South), [0.6, 0.2, 0.75], [0.9, 0.7, 1.0]);
        assert_box(turned(Direction::East), [0.75, 0.2, 0.1], [1.0, 0.7, 0.4]);
        assert_box(turned(Direction::West), [0.0, 0.2, 0.6], [0.25, 0.7, 0.9]);
        assert_box(turned(Direction::Up), [0.1, 0.75, 0.2], [0.4, 1.0, 0.7]);
        assert_box(turned(Direction::Down), [0.1, 0.0, 0.3], [0.4, 0.25, 0.8]);
    }

    #[test]
    fn a_shape_turns_box_by_box() {
        // A stair facing north: a bottom slab and a step over its northern half.
        let stair = [
            aabb([0.0, 0.0, 0.0], [1.0, 0.5, 1.0]),
            aabb([0.0, 0.5, 0.0], [1.0, 1.0, 0.5]),
        ];
        let east = ShapeUtils::rotate_shape_to(&stair, Direction::East);
        assert_eq!(east.len(), 2);
        assert_box(east[0], [0.0, 0.0, 0.0], [1.0, 0.5, 1.0]);
        assert_box(east[1], [0.5, 0.5, 0.0], [1.0, 1.0, 1.0]);

        // Upside down about Z.
        let flipped = ShapeUtils::rotate_shape(&stair, Vec3::Z, 180.0);
        assert_box(flipped[0], [0.0, 0.5, 0.0], [1.0, 1.0, 1.0]);
        assert_box(flipped[1], [0.0, 0.0, 0.0], [1.0, 0.5, 0.5]);

        assert!(ShapeUtils::rotate_shape_to(&[], Direction::Up).is_empty());
    }

    #[test]
    fn yxy_applies_its_three_turns_in_order() {
        let rotate = Vector3fHelper::rotate_yxy;
        // Y by 90 takes X to -Z, and X by 90 then takes -Z to Y.
        assert_vec(
            rotate(Vec3::X, Vec3::new(FRAC_PI_2, FRAC_PI_2, 0.0)),
            Vec3::Y,
        );
        // With the first turn gone X sits on the X axis, so only the last one moves it.
        assert_vec(
            rotate(Vec3::X, Vec3::new(FRAC_PI_2, 0.0, FRAC_PI_2)),
            Vec3::NEG_Z,
        );
    }

    #[test]
    fn projecting_keeps_only_the_part_along_the_target() {
        let a = Vec3::new(3.0, 4.0, 5.0);
        assert_vec(Vector3fHelper::project(a, Vec3::Y * 2.0), Vec3::Y * 4.0);
        assert_vec(
            Vector3fHelper::project(a, Vec3::new(1.0, 1.0, 0.0)),
            Vec3::new(3.5, 3.5, 0.0),
        );
        assert_eq!(Vector3fHelper::project(a, Vec3::ZERO), Vec3::ZERO);
        // Short enough for its squared length to be subnormal.
        let tiny = Vector3fHelper::project(a, Vec3::X * 1.0e-20);
        assert!(tiny.abs_diff_eq(Vec3::X * 3.0, 1e-3), "{tiny}");
    }

    #[test]
    fn the_closest_point_is_where_the_mouse_ray_passes_the_axis() {
        let closest = Vector3fHelper::closest_point_on_line;
        // Straight down over x = 3, two units to the side of the X axis.
        let down = closest(Vec3::new(3.0, 5.0, 2.0), Vec3::NEG_Y, Vec3::ZERO, Vec3::X);
        assert_vec(down, Vec3::X * 3.0);
        // Neither direction is a unit vector here, and the lines cross at (4, 0, 0).
        let crossing = closest(
            Vec3::new(0.0, 4.0, 0.0),
            Vec3::new(2.0, -2.0, 0.0),
            Vec3::X,
            Vec3::X * 5.0,
        );
        assert_vec(crossing, Vec3::X * 4.0);
        // Parallel: the ray's origin projected onto the line.
        assert_vec(
            closest(Vec3::new(7.0, 1.0, 0.0), Vec3::X, Vec3::ZERO, Vec3::X),
            Vec3::X * 7.0,
        );
        // A line without a direction is a point.
        assert_vec(closest(Vec3::ONE, Vec3::X, Vec3::Y, Vec3::ZERO), Vec3::Y);
        // Garbage in must not come out looking like an answer.
        assert!(closest(Vec3::ONE, Vec3::NAN, Vec3::Y, Vec3::X).is_nan());
    }

    #[test]
    fn a_signed_angle_follows_the_right_hand() {
        let angle = Vector3fHelper::signed_angle;
        assert!((angle(Vec3::X, Vec3::Y, Vec3::Z) - FRAC_PI_2).abs() < 1e-6);
        assert!((angle(Vec3::Y, Vec3::X, Vec3::Z) + FRAC_PI_2).abs() < 1e-6);
        assert!((angle(Vec3::X, Vec3::Y, Vec3::NEG_Z) + FRAC_PI_2).abs() < 1e-6);
        assert_eq!(angle(Vec3::X, Vec3::X, Vec3::Z), 0.0);
    }

    #[test]
    fn a_baked_array_is_indexed_x_y_z() {
        let baked = Builder3D::default()
            .aisle(["ab ", "ccc"])
            .aisle(["  a", "?bc"])
            .where_symbol('a', 1)
            .where_symbol('b', 2)
            .where_symbol('c', 3)
            .bake(0)
            .unwrap();
        assert_eq!((baked.len(), baked[0].len(), baked[0][0].len()), (3, 2, 2));
        assert_eq!(baked[0], vec![vec![1, 0], vec![3, 0]]);
        assert_eq!(baked[1], vec![vec![2, 0], vec![3, 2]]);
        assert_eq!(baked[2], vec![vec![0, 1], vec![3, 3]]);
    }

    #[test]
    fn ragged_aisles_pad_or_fail_but_never_panic() {
        let builder = Builder3D::default().where_symbol('a', 1);
        assert_eq!(builder.bake(0), None);
        assert_eq!(builder.clone().aisle([""; 0]).bake(0), None);

        let builder = builder.aisle(["aa", "aa"]);
        assert_eq!(builder.clone().aisle(["aa"]).bake(0), None);
        assert_eq!(builder.clone().aisle(["aaa", "aa"]).bake(0), None);
        assert_eq!(
            builder.aisle(["a", "aa", "ignored"]).bake(0),
            Some(vec![
                vec![vec![1, 1], vec![1, 1]],
                vec![vec![1, 0], vec![1, 1]]
            ])
        );
    }
}
