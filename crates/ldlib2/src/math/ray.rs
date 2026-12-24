//! `math.Ray` — a segment from a start to an end, used for picking and for gizmo dragging.
//!
//! `Ray.clip(VoxelShape)` is absent: it needs a block shape, which belongs to the renderer half of
//! the library rather than to `math`. Everything else here is pure.

use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ray {
    pub start_pos: Vec3,
    pub end_pos: Vec3,
}

/// The length `create_infinite` substitutes for "infinite", because a segment always has an end.
pub const INFINITE_LENGTH: f32 = 100.0;

impl Ray {
    pub const fn new(start_pos: Vec3, end_pos: Vec3) -> Self {
        Self { start_pos, end_pos }
    }

    /// A ray from `start_pos` towards `direction`, `length` long.
    pub fn directed(start_pos: Vec3, direction: Vec3, length: f32) -> Self {
        let unit = direction.normalize_or_zero();
        Self::new(start_pos, start_pos + unit * length)
    }

    /// As [`Ray::directed`] but at [`INFINITE_LENGTH`].
    pub fn infinite(start_pos: Vec3, direction: Vec3) -> Self {
        Self::directed(start_pos, direction, INFINITE_LENGTH)
    }

    /// `end - start`, unnormalised — its length is the ray's reach.
    pub fn direction(&self) -> Vec3 {
        self.end_pos - self.start_pos
    }

    /// The point `t` of the way along the ray. `t` outside `0..=1` runs past the ends.
    pub fn point(&self, t: f32) -> Vec3 {
        self.start_pos + self.direction() * t
    }

    /// The same ray, extended to [`INFINITE_LENGTH`].
    pub fn to_infinite(&self) -> Ray {
        Ray::infinite(self.start_pos, self.direction())
    }

    /// Moves both ends through a matrix. Rotation and translation only — a scale in the matrix
    /// changes the reach, which is what the caller asked for.
    pub fn transformed(&self, transform: Mat4) -> Ray {
        Ray::new(
            transform.transform_point3(self.start_pos),
            transform.transform_point3(self.end_pos),
        )
    }

    pub fn world_to_local(&self, world_to_local: Mat4) -> Ray {
        self.transformed(world_to_local)
    }

    pub fn local_to_world(&self, local_to_world: Mat4) -> Ray {
        self.transformed(local_to_world)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directed_ray_lands_at_the_right_length() {
        let ray = Ray::directed(Vec3::ZERO, Vec3::X, 5.0);
        assert_eq!(ray.end_pos, Vec3::X * 5.0);
        assert!((ray.direction().length() - 5.0).abs() < 1e-5);
    }

    #[test]
    fn points_run_along_the_segment() {
        let ray = Ray::new(Vec3::ZERO, Vec3::X * 10.0);
        assert_eq!(ray.point(0.0), Vec3::ZERO);
        assert_eq!(ray.point(1.0), Vec3::X * 10.0);
        assert_eq!(ray.point(0.5), Vec3::X * 5.0);
        assert_eq!(ray.point(2.0), Vec3::X * 20.0);
    }

    #[test]
    fn transforming_moves_both_ends() {
        let ray = Ray::new(Vec3::ZERO, Vec3::X);
        let moved = ray.transformed(Mat4::from_translation(Vec3::Y));
        assert_eq!(moved.start_pos, Vec3::Y);
        assert_eq!(moved.end_pos, Vec3::Y + Vec3::X);
    }
}