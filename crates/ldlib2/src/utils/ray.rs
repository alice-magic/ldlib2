//! `utils.RayTraceHelper` and `utils.FluidHelper` — finding the block a player looks at, and what
//! little of a fluid is known without the game.
//!
//! The Java tracer reads two things from the game. From the `Player` it wants a position and two
//! angles, which is [`Viewer`]. From the `Level` it wants the block at a position, which is a closure
//! the caller passes in: a predicate for [`RayTraceHelper::ray_trace_until`], a collision shape for
//! [`RayTraceHelper::ray_trace_range`]. The `Player` overloads are then
//! `ray_trace_…(viewer.origin(), viewer.target(range), …)`.
//!
//! `PredicateTraceResult` is a position and a face, or neither when `missed()`. That is
//! `Option<BlockPosFace>`. The `null` Java returns for a NaN coordinate is a miss as well.
//!
//! # `rayTraceRange`
//!
//! In Java this is one call to `Level.clip`. Its replacement walks the same cells
//! [`RayTraceHelper::ray_trace_until`] does and clips against each cell's boxes by the rules of
//! `VoxelShape.clip`. **Deviation:** it inherits that walk's limit of [`MAX_STEPS`] cells, where
//! `Level.clip` has none. Fluids are ignored, as the Java asks for with `ClipContext.Fluid.NONE`.
//!
//! # `FluidHelper`
//!
//! [`FluidHelper`] keeps its two constants. Everything else in the class — colour, still texture,
//! display name, temperature, density, whether it can be placed or evaporates, the bucket sounds —
//! is a lookup on NeoForge's `FluidType`, so without that registry there is nothing left to port.
//! `toRealFluidStack` returns its argument.

use glam::{DVec3, IVec3, Vec3};

use super::data::{BlockPos, BlockPosFace, Direction};
use super::shape::Aabb;

/// How many cells a trace visits, beyond the one it starts in, before giving up.
pub const MAX_STEPS: usize = 201;

/// `VoxelShape` and `AABB` treat anything smaller as nothing.
const EPSILON: f64 = 1.0e-7;

/// What the Java tracer reads off a `Player`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewer {
    /// The feet, as `getX()`, `getY()` and `getZ()` report them.
    pub position: DVec3,
    pub eye_height: f32,
    /// `getXRot()` — pitch in degrees, positive looking down.
    pub x_rot: f32,
    /// `getYRot()` — yaw in degrees, zero looking south and increasing towards west.
    pub y_rot: f32,
}

impl Viewer {
    /// `getTraceOrigin` — the eyes.
    pub fn origin(&self) -> DVec3 {
        self.position + DVec3::Y * f64::from(self.eye_height)
    }

    /// `getTraceTarget` — the point `range` blocks ahead of the eyes.
    ///
    /// Java goes through `Mth.sin`, a 65536 entry table. This is the real sine, so the two differ in
    /// about the fifth decimal.
    pub fn target(&self, range: f64) -> DVec3 {
        let (yaw_sin, yaw_cos) = self.y_rot.to_radians().sin_cos();
        let (pitch_sin, pitch_cos) = self.x_rot.to_radians().sin_cos();
        let look = Vec3::new(-yaw_sin * pitch_cos, -pitch_sin, yaw_cos * pitch_cos);
        self.origin() + look.as_dvec3() * range
    }
}

/// `BlockHitResult` — the face that was hit and the exact point on it.
///
/// `isInside()` is not carried over. Nothing in the library reads it, and a trace that starts inside a
/// box reports a point in the starting cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockHit {
    pub face: BlockPosFace,
    pub location: DVec3,
}

/// `utils.RayTraceHelper`.
pub struct RayTraceHelper;

impl RayTraceHelper {
    /// `rayTraceUntil` — walks the cells from `start` to `end` and stops at the first one
    /// `predicate` accepts. The face is the one the ray came in through.
    ///
    /// The starting cell counts. It has no entry face, so it reports the direction of travel.
    pub fn ray_trace_until(
        start: DVec3,
        end: DVec3,
        mut predicate: impl FnMut(BlockPos) -> bool,
    ) -> Option<BlockPosFace> {
        if start.is_nan() || end.is_nan() {
            return None;
        }
        let target = end.floor().as_ivec3();
        let mut current = start.floor().as_ivec3();
        if predicate(current) {
            let travel = (target.as_dvec3() - current.as_dvec3()).as_vec3();
            return Some(BlockPosFace {
                pos: current,
                facing: Direction::nearest(travel),
            });
        }

        let mut start = start;
        for _ in 0..MAX_STEPS {
            if start.is_nan() || current == target {
                return None;
            }
            let delta = end - start;
            let steps = [0, 1, 2]
                .map(|axis| next_boundary(current[axis], target[axis], start[axis], delta[axis]));
            let [x, y, z] = steps.map(|(_, fraction)| fraction);
            let axis = if x < y && x < z {
                0
            } else if y < z {
                1
            } else {
                2
            };

            let forwards = target[axis] > current[axis];
            let (boundary, fraction) = steps[axis];
            start += delta * fraction;
            start[axis] = boundary;
            current = cell_past(start, axis, forwards);

            if predicate(current) {
                return Some(BlockPosFace {
                    pos: current,
                    facing: entry_face(axis, forwards),
                });
            }
        }
        None
    }

    /// `rayTraceRange` — the first collision box between `start` and `end`.
    ///
    /// `shape_at` gives the boxes of the block at a position, relative to that block, as
    /// `BlockState.getCollisionShape` does. Air is an empty list.
    pub fn ray_trace_range(
        start: DVec3,
        end: DVec3,
        mut shape_at: impl FnMut(BlockPos) -> Vec<Aabb>,
    ) -> Option<BlockHit> {
        let mut hit = None;
        Self::ray_trace_until(start, end, |pos| {
            let corner = pos.as_dvec3();
            hit = clip(&shape_at(pos), start - corner, end - corner).map(|(facing, point)| {
                BlockHit {
                    face: BlockPosFace { pos, facing },
                    location: point + corner,
                }
            });
            hit.is_some()
        });
        hit
    }
}

/// Where the ray next leaves its cell along one axis, and how far along what is left of the ray that
/// is. An axis with no cells left to cross reports a boundary nothing reaches.
fn next_boundary(cell: i32, target: i32, start: f64, delta: f64) -> (f64, f64) {
    const OUT_OF_REACH: f64 = 999.0;
    let boundary = match target.cmp(&cell) {
        std::cmp::Ordering::Greater => f64::from(cell) + 1.0,
        std::cmp::Ordering::Less => f64::from(cell),
        std::cmp::Ordering::Equal => return (OUT_OF_REACH, OUT_OF_REACH),
    };
    let fraction = (boundary - start) / delta;
    // Already on the boundary: a hair before every other axis, so this one is crossed first. As in
    // Java, crossing it moves the other two back by as much, which can brush a neighbouring cell.
    (boundary, if fraction == 0.0 { -1.0e-4 } else { fraction })
}

/// The cell a ray enters when it reaches `point`, which lies exactly on a boundary across `axis`.
/// Rounding down gives the cell above that boundary, which is the wrong one when going backwards.
fn cell_past(point: DVec3, axis: usize, forwards: bool) -> IVec3 {
    let mut cell = point.floor().as_ivec3();
    if !forwards {
        cell[axis] = cell[axis].saturating_sub(1);
    }
    cell
}

/// The face a ray travelling along `axis` comes in through.
fn entry_face(axis: usize, forwards: bool) -> Direction {
    let (from_below, from_above) = [
        (Direction::West, Direction::East),
        (Direction::Down, Direction::Up),
        (Direction::North, Direction::South),
    ][axis];
    if forwards { from_below } else { from_above }
}

/// `VoxelShape.clip` — the nearest face of `shape` between `start` and `end`, and the point on it.
///
/// A ray that begins inside a box has no face to come in through. The game reports a point just
/// ahead of the start and the face looking back at the viewer.
pub(crate) fn clip(shape: &[Aabb], start: DVec3, end: DVec3) -> Option<(Direction, DVec3)> {
    let delta = end - start;
    if delta.length_squared() < EPSILON {
        return None;
    }
    let ahead = start + delta * 0.001;
    let is_inside = |aabb: &Aabb| ahead.cmpge(aabb.min).all() && ahead.cmplt(aabb.max).all();
    if shape.iter().any(is_inside) {
        return Some((Direction::nearest(delta.as_vec3()).opposite(), ahead));
    }

    let mut nearest = 1.0;
    let mut facing = None;
    for aabb in shape {
        for axis in 0..3 {
            if delta[axis].abs() <= EPSILON {
                continue;
            }
            let forwards = delta[axis] > 0.0;
            let side = if forwards { aabb.min } else { aabb.max }[axis];
            let fraction = (side - start[axis]) / delta[axis];
            if fraction > 0.0
                && fraction < nearest
                && is_on_side(aabb, axis, start + delta * fraction)
            {
                nearest = fraction;
                facing = Some(entry_face(axis, forwards));
            }
        }
    }
    facing.map(|facing| (facing, start + delta * nearest))
}

/// Whether `point`, known to lie in the plane of one of the sides across `axis`, is on that side.
fn is_on_side(aabb: &Aabb, axis: usize, point: DVec3) -> bool {
    (0..3).filter(|other| *other != axis).all(|other| {
        aabb.min[other] - EPSILON < point[other] && point[other] < aabb.max[other] + EPSILON
    })
}

/// `utils.FluidHelper` — see the module header for what is missing and why.
pub struct FluidHelper;

impl FluidHelper {
    /// `getBucket()`, which is `FluidType.BUCKET_VOLUME`.
    pub const BUCKET: i32 = 1000;
    /// `getUnit()`.
    pub const UNIT: &'static str = "mB";
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64, z: f64) -> DVec3 {
        DVec3::new(x, y, z)
    }

    fn face(pos: [i32; 3], facing: Direction) -> Option<BlockPosFace> {
        Some(BlockPosFace {
            pos: pos.into(),
            facing,
        })
    }

    fn full_block() -> Vec<Aabb> {
        vec![Aabb::new(DVec3::ZERO, DVec3::ONE)]
    }

    fn bottom_slab() -> Vec<Aabb> {
        vec![Aabb::new(DVec3::ZERO, at(1.0, 0.5, 1.0))]
    }

    #[test]
    fn a_viewer_looks_where_the_game_says() {
        let looking = |x_rot, y_rot| {
            Viewer {
                position: at(10.0, 64.0, -3.0),
                eye_height: 1.5,
                x_rot,
                y_rot,
            }
            .target(4.0)
        };
        let eyes = at(10.0, 65.5, -3.0);
        for (x_rot, y_rot, towards) in [
            (0.0, 0.0, DVec3::Z),
            (0.0, 90.0, DVec3::NEG_X),
            (0.0, 180.0, DVec3::NEG_Z),
            (0.0, -90.0, DVec3::X),
            (90.0, 0.0, DVec3::NEG_Y),
            (-90.0, 0.0, DVec3::Y),
        ] {
            let target = looking(x_rot, y_rot);
            assert!(
                target.abs_diff_eq(eyes + towards * 4.0, 1e-5),
                "pitch {x_rot} yaw {y_rot} looked at {target}"
            );
        }
        // Half way down and facing south: sin 45 = cos 45 = 0.7071068.
        let half = 4.0 * std::f64::consts::FRAC_1_SQRT_2;
        assert!(looking(45.0, 0.0).abs_diff_eq(eyes + at(0.0, -half, half), 1e-5));
    }

    #[test]
    fn a_trace_reports_the_face_it_came_in_through() {
        let centre = DVec3::splat(0.5);
        for (direction, facing) in [
            (IVec3::X, Direction::West),
            (IVec3::NEG_X, Direction::East),
            (IVec3::Y, Direction::Down),
            (IVec3::NEG_Y, Direction::Up),
            (IVec3::Z, Direction::North),
            (IVec3::NEG_Z, Direction::South),
        ] {
            let wanted = direction * 3;
            let hit = RayTraceHelper::ray_trace_until(
                centre,
                centre + direction.as_dvec3() * 5.0,
                |pos| pos == wanted,
            );
            assert_eq!(hit, face(wanted.into(), facing));
        }
    }

    #[test]
    fn a_trace_visits_every_cell_on_the_way() {
        // y climbs a quarter of a block per block of x, from 0.5: it passes y = 1 at x = 2.5.
        let mut visited = Vec::new();
        let hit = RayTraceHelper::ray_trace_until(at(0.5, 0.5, 0.5), at(4.5, 1.5, 0.5), |pos| {
            visited.push(pos.to_array());
            false
        });
        assert_eq!(hit, None);
        assert_eq!(
            visited,
            [
                [0, 0, 0],
                [1, 0, 0],
                [2, 0, 0],
                [2, 1, 0],
                [3, 1, 0],
                [4, 1, 0]
            ]
        );
    }

    #[test]
    fn a_trace_starting_on_a_boundary_goes_backwards_into_the_right_cell() {
        let mut visited = Vec::new();
        RayTraceHelper::ray_trace_until(at(1.0, 0.5, 0.5), at(-0.5, 0.5, 0.5), |pos| {
            visited.push(pos.x);
            false
        });
        assert_eq!(visited, [1, 0, -1]);
    }

    /// Java's answer, not the ideal one: the ray never goes below y = 0.
    #[test]
    fn a_trace_starting_on_an_edge_brushes_the_cell_behind_it() {
        let mut visited = Vec::new();
        RayTraceHelper::ray_trace_until(at(1.0, 0.0, 0.5), at(-0.5, 0.75, 0.5), |pos| {
            visited.push(pos.to_array());
            false
        });
        assert_eq!(visited, [[1, 0, 0], [0, -1, 0], [0, 0, 0], [-1, 0, 0]]);
    }

    #[test]
    fn the_starting_cell_reports_the_direction_of_travel() {
        let hit = RayTraceHelper::ray_trace_until(at(0.5, 0.5, 0.5), at(1.5, 0.5, 5.5), |_| true);
        assert_eq!(hit, face([0, 0, 0], Direction::South));
    }

    #[test]
    fn a_trace_gives_up_after_its_last_step() {
        let trace = |x| {
            RayTraceHelper::ray_trace_until(at(0.5, 0.5, 0.5), at(400.5, 0.5, 0.5), |pos| {
                pos.x == x
            })
        };
        assert_eq!(trace(201), face([201, 0, 0], Direction::West));
        assert_eq!(trace(202), None);
    }

    #[test]
    fn unusable_coordinates_miss_instead_of_panicking() {
        let trace = |start, end| RayTraceHelper::ray_trace_until(start, end, |_| false);
        assert_eq!(
            RayTraceHelper::ray_trace_until(DVec3::NAN, DVec3::ZERO, |_| true),
            None
        );
        assert_eq!(
            RayTraceHelper::ray_trace_until(DVec3::ZERO, DVec3::NAN, |_| true),
            None
        );
        assert_eq!(trace(DVec3::ZERO, DVec3::INFINITY), None);
        assert_eq!(trace(DVec3::NEG_INFINITY, DVec3::ZERO), None);
        assert_eq!(trace(DVec3::splat(-1e300), DVec3::splat(1e300)), None);
        assert_eq!(trace(DVec3::ZERO, DVec3::ZERO), None);
    }

    #[test]
    fn a_range_trace_hits_a_box_at_a_known_point() {
        let hit = RayTraceHelper::ray_trace_range(at(0.5, 0.5, 0.5), at(10.5, 0.5, 0.5), |pos| {
            if pos.x == 5 { full_block() } else { Vec::new() }
        })
        .unwrap();
        assert_eq!(Some(hit.face), face([5, 0, 0], Direction::West));
        assert!(hit.location.abs_diff_eq(at(5.0, 0.5, 0.5), 1e-12));

        // Falling one block per block of x along y = 3.75 - x, onto a floor of slabs: the top at
        // y = 0.5 is reached at x = 3.25.
        let hit = RayTraceHelper::ray_trace_range(at(0.25, 3.5, 0.5), at(4.25, -0.5, 0.5), |pos| {
            if pos.y == 0 {
                bottom_slab()
            } else {
                Vec::new()
            }
        })
        .unwrap();
        assert_eq!(Some(hit.face), face([3, 0, 0], Direction::Up));
        assert!(hit.location.abs_diff_eq(at(3.25, 0.5, 0.5), 1e-12));
    }

    #[test]
    fn a_range_trace_passes_over_a_slab_to_the_block_behind() {
        let hit =
            RayTraceHelper::ray_trace_range(
                at(0.5, 0.75, 0.5),
                at(5.5, 0.75, 0.5),
                |pos| match pos.x {
                    2 => bottom_slab(),
                    4 => full_block(),
                    _ => Vec::new(),
                },
            )
            .unwrap();
        assert_eq!(Some(hit.face), face([4, 0, 0], Direction::West));
        assert!(hit.location.abs_diff_eq(at(4.0, 0.75, 0.5), 1e-12));
    }

    #[test]
    fn the_nearest_of_several_boxes_wins_whatever_their_order() {
        let near = Aabb::new(at(0.25, 0.0, 0.0), at(0.5, 1.0, 1.0));
        let far = Aabb::new(at(0.75, 0.0, 0.0), at(1.0, 1.0, 1.0));
        for shape in [vec![near, far], vec![far, near]] {
            let hit =
                RayTraceHelper::ray_trace_range(at(-1.0, 0.5, 0.5), at(3.0, 0.5, 0.5), |pos| {
                    if pos == IVec3::ZERO {
                        shape.clone()
                    } else {
                        Vec::new()
                    }
                })
                .unwrap();
            assert!(hit.location.abs_diff_eq(at(0.25, 0.5, 0.5), 1e-12));
        }
    }

    #[test]
    fn a_range_trace_from_inside_a_box_looks_back() {
        let hit =
            RayTraceHelper::ray_trace_range(at(0.5, 0.5, 0.5), at(2.5, 0.5, 0.5), |_| full_block())
                .unwrap();
        assert_eq!(Some(hit.face), face([0, 0, 0], Direction::West));
        assert!(hit.location.abs_diff_eq(at(0.502, 0.5, 0.5), 1e-12));
    }

    #[test]
    fn a_range_trace_that_stops_short_misses() {
        let trace = |x| {
            RayTraceHelper::ray_trace_range(at(0.5, 0.5, 0.5), at(x, 0.5, 0.5), |pos| {
                if pos.x == 1 {
                    vec![Aabb::new(at(0.5, 0.0, 0.0), DVec3::ONE)]
                } else {
                    Vec::new()
                }
            })
        };
        // The box starts at x = 1.5: one trace ends in front of it in the same cell, one inside it.
        assert_eq!(trace(1.25), None);
        assert!(trace(1.75).is_some());
    }

    #[test]
    fn a_bucket_is_a_thousand_millibuckets() {
        assert_eq!(
            format!("{} {}", FluidHelper::BUCKET, FluidHelper::UNIT),
            "1000 mB"
        );
    }
}
