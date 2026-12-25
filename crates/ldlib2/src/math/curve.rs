//! `math.curve` — parametric curves, which is how the editor stores a wire's shape.
//!
//! Java generics one curve over its point type (`Curve<Vector2f>`); Rust does the same with an
//! associated type. The NBT round-trip is serde here rather than `INBTSerializable`, and the field
//! order is preserved so a file written by the Java reads back identically.

use glam::{Vec2, Vec3};

use super::interpolations;

/// A curve sampled by `t` in `0..=1`.
pub trait Curve {
    /// The point this curve is at `t`. Values outside the range are the caller's business.
    fn get_point(&self, t: f32) -> Self::Point;

    /// `size` evenly spaced samples. Fewer than two is a mistake the Java throws on; here it
    /// returns what it can, because a polyline of one point is a legitimate degenerate wire.
    fn get_points(&self, size: usize) -> Vec<Self::Point> {
        (0..size)
            .map(|i| self.get_point(i as f32 / (size.saturating_sub(1).max(1)) as f32))
            .collect()
    }

    type Point;
}

/// A cubic Bezier in 2D, stored as its four control points.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CubicBezierCurve2 {
    pub p0: Vec2,
    pub c0: Vec2,
    pub c1: Vec2,
    pub p1: Vec2,
}

impl CubicBezierCurve2 {
    pub const fn new(start: Vec2, control1: Vec2, control2: Vec2, end: Vec2) -> Self {
        Self {
            p0: start,
            c0: control1,
            c1: control2,
            p1: end,
        }
    }
}

impl Curve for CubicBezierCurve2 {
    type Point = Vec2;

    fn get_point(&self, t: f32) -> Vec2 {
        Vec2::new(
            interpolations::cubic_bezier(t as f64, self.p0.x as f64, self.c0.x as f64, self.c1.x as f64, self.p1.x as f64) as f32,
            interpolations::cubic_bezier(t as f64, self.p0.y as f64, self.c0.y as f64, self.c1.y as f64, self.p1.y as f64) as f32,
        )
    }
}

/// A cubic Bezier in 3D, stored as its four control points.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CubicBezierCurve3 {
    pub p0: Vec3,
    pub c0: Vec3,
    pub c1: Vec3,
    pub p1: Vec3,
}

impl CubicBezierCurve3 {
    pub const fn new(start: Vec3, control1: Vec3, control2: Vec3, end: Vec3) -> Self {
        Self {
            p0: start,
            c0: control1,
            c1: control2,
            p1: end,
        }
    }
}

impl Curve for CubicBezierCurve3 {
    type Point = Vec3;

    fn get_point(&self, t: f32) -> Vec3 {
        let axis = |a: f32, b: f32, c: f32, d: f32| {
            interpolations::cubic_bezier(t as f64, a as f64, b as f64, c as f64, d as f64) as f32
        };
        Vec3::new(
            axis(self.p0.x, self.c0.x, self.c1.x, self.p1.x),
            axis(self.p0.y, self.c0.y, self.c1.y, self.p1.y),
            axis(self.p0.z, self.c0.z, self.c1.z, self.p1.z),
        )
    }
}

/// What an explicit curve's handles are doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepHold {
    None,
    Left,
    Right,
}

/// A cubic Bezier whose x is the parameter, so the curve is a function of x.
///
/// This is the form a node wire is stored in, because a wire must never double back: two points on
/// it share an x, and a renderer has to be able to ask "what is y at this x". Two consequences the
/// plain [`CubicBezierCurve2`] does not have:
///
/// * **A step.** A handle collapsed onto an endpoint's x but not its y is a step, not a smooth
///   handle — the curve jumps vertically at that end.
/// * **`get_point` is not the Bezier.** Outside the flat region it solves for the parameter whose x
///   matches `t`, by bisection-and-Newton, because evaluating the Bezier at `t` would give the wrong
///   x.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ExplicitCubicBezierCurve2 {
    pub p0: Vec2,
    pub c0: Vec2,
    pub c1: Vec2,
    pub p1: Vec2,
}

impl ExplicitCubicBezierCurve2 {
    pub const fn new(start: Vec2, control1: Vec2, control2: Vec2, end: Vec2) -> Self {
        Self {
            p0: start,
            c0: control1,
            c1: control2,
            p1: end,
        }
    }

    /// Collapsed x with a distinct y marks a step; equal x *and* y is a zero-weight smooth handle,
    /// which is what a straight wire's handles look like.
    fn step_hold(&self) -> StepHold {
        if self.c0.x == self.p0.x && self.c0.y != self.p0.y {
            return if self.c0.y > self.p0.y {
                StepHold::Left
            } else {
                StepHold::Right
            };
        }
        if self.c1.x == self.p1.x && self.c1.y != self.p1.y {
            return if self.c1.y > self.p1.y {
                StepHold::Right
            } else {
                StepHold::Left
            };
        }
        StepHold::None
    }

    pub fn is_step(&self) -> bool {
        self.step_hold() != StepHold::None
    }

    /// `get_point(t).y` without allocating — the editor samples this per pixel.
    pub fn get_y(&self, t: f32) -> f32 {
        if self.c0.x == self.p0.x && self.c0.y != self.p0.y {
            return if self.c0.y > self.p0.y { self.p0.y } else { self.p1.y };
        }
        if self.c1.x == self.p1.x && self.c1.y != self.p1.y {
            return if self.c1.y > self.p1.y { self.p1.y } else { self.p0.y };
        }
        if t.is_nan() || t <= 0.0 {
            return self.p0.y;
        }
        if t >= 1.0 {
            return self.p1.y;
        }
        let dx = self.p1.x - self.p0.x;
        if dx <= 0.0 {
            return self.p1.y;
        }
        // Divided as `f64`, as in the Java: the last digits of a handle are seen in the height.
        let along = |x: f32| (f64::from(x - self.p0.x) / f64::from(dx)).clamp(0.0, 1.0);
        let (left, right) = (along(self.c0.x), along(self.c1.x));
        // Handles at exactly a third and two thirds make the Bezier's own x *is* the parameter, so
        // the solve is skipped rather than approximated.
        let u = if (left - 1.0 / 3.0).abs() <= 1e-6 && (right - 2.0 / 3.0).abs() <= 1e-6 {
            t as f64
        } else {
            solve_parameter_for_x(left, right, t as f64)
        };
        interpolations::cubic_bezier(u, self.p0.y as f64, self.c0.y as f64, self.c1.y as f64, self.p1.y as f64)
            as f32
    }
}

impl Curve for ExplicitCubicBezierCurve2 {
    type Point = Vec2;

    fn get_point(&self, t: f32) -> Vec2 {
        match self.step_hold() {
            StepHold::None => {}
            // A step is a vertical jump at the held end, so x still runs linearly across.
            hold => {
                let y = if hold == StepHold::Left { self.p0.y } else { self.p1.y };
                return Vec2::new(self.p0.x + t * (self.p1.x - self.p0.x), y);
            }
        }
        if t.is_nan() || t <= 0.0 {
            return self.p0;
        }
        if t >= 1.0 {
            return self.p1;
        }
        let dx = self.p1.x - self.p0.x;
        if dx <= 0.0 {
            return self.p1;
        }
        Vec2::new(self.p0.x + t * dx, self.get_y(t))
    }

    /// A step flattens to three points — start, the jump, end — because sampling it evenly would
    /// spend most of them on the vertical run.
    fn get_points(&self, size: usize) -> Vec<Vec2> {
        if let Some(jump_y) = match self.step_hold() {
            StepHold::None => None,
            StepHold::Left => Some(self.p0.y),
            StepHold::Right => Some(self.p1.y),
        } {
            let jump = Vec2::new(
                if jump_y == self.p0.y { self.p1.x } else { self.p0.x },
                jump_y,
            );
            return vec![self.p0, jump, self.p1];
        }

        let min_x = self.p0.x.min(self.p1.x);
        let max_x = self.p0.x.max(self.p1.x);
        // Clamped into the span: a handle dragged past an endpoint would otherwise push samples
        // outside the wire's own x range.
        let c0x = self.c0.x.clamp(min_x, max_x) as f64;
        let c1x = self.c1.x.clamp(min_x, max_x) as f64;
        let last = size.saturating_sub(1).max(1) as f64;
        (0..size)
            .map(|i| {
                let u = i as f64 / last;
                Vec2::new(
                    interpolations::cubic_bezier(u, self.p0.x as f64, c0x, c1x, self.p1.x as f64) as f32,
                    interpolations::cubic_bezier(u, self.p0.y as f64, self.c0.y as f64, self.c1.y as f64, self.p1.y as f64) as f32,
                )
            })
            .collect()
    }
}

/// Inverts `CubicBezier(u, 0, left, right, 1)` for the `u` that produces `target`.
///
/// Newton with a bisection fallback: the slope can vanish, and a pure Newton walk then diverges, so
/// every step is kept inside the bracket `[lo, hi]` and a failed step halves the interval instead.
fn solve_parameter_for_x(left: f64, right: f64, target: f64) -> f64 {
    let mut lo = 0.0;
    let mut hi = 1.0;
    let mut u = target;
    let eps = (1e-7f64).max(4.0 * target.abs().mul_add(f64::EPSILON, f64::EPSILON));
    for _ in 0..40 {
        // Term by term rather than through `cubic_bezier`, because u stays in [0, 1] and the first
        // term is therefore exactly +0 — which is what makes the error's sign meaningful.
        let inv = 1.0 - u;
        let uu = u * u;
        let error = 3.0 * inv * inv * u * left + 3.0 * inv * uu * right + uu * u - target;
        if error.abs() <= eps {
            return u;
        }
        if error < 0.0 {
            lo = u;
        } else {
            hi = u;
        }
        let slope = 3.0 * (inv * inv * left + 2.0 * inv * u * (right - left) + uu * (1.0 - right));
        let next = if slope > 1e-12 { u - error / slope } else { f64::NAN };
        u = if next > lo && next < hi { next } else { 0.5 * (lo + hi) };
    }
    u
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bezier_starts_and_ends_on_its_control_points() {
        let curve = CubicBezierCurve2::new(Vec2::ZERO, Vec2::X, Vec2::splat(2.0), Vec2::splat(3.0));
        assert_eq!(curve.get_point(0.0), Vec2::ZERO);
        assert_eq!(curve.get_point(1.0), Vec2::splat(3.0));
        assert_eq!(curve.get_points(3).len(), 3);
    }

    #[test]
    fn a_three_d_bezier_evaluates_every_axis() {
        let curve = CubicBezierCurve3::new(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Vec3::splat(1.0),
        );
        assert_eq!(curve.get_point(0.0), Vec3::ZERO);
        let middle = curve.get_point(0.5);
        assert!(middle.x > 0.0 && middle.y > 0.0 && middle.z > 0.0);
    }

    #[test]
    fn an_explicit_curve_is_a_function_of_x() {
        let curve = ExplicitCubicBezierCurve2::new(
            Vec2::ZERO,
            Vec2::new(1.0 / 3.0, 0.0),
            Vec2::new(2.0 / 3.0, 1.0),
            Vec2::ONE,
        );
        assert!(!curve.is_step());
        // Handles at a third and two thirds make x run with the parameter, so x(t) == t.
        for t in [0.1f32, 0.3, 0.5, 0.7, 0.9] {
            assert!((curve.get_point(t).x - t).abs() < 1e-3, "x({t}) was {}", curve.get_point(t).x);
        }
        assert_eq!(curve.get_y(0.0), 0.0);
        assert_eq!(curve.get_y(1.0), 1.0);
    }

    #[test]
    fn a_collapsed_handle_makes_a_step() {
        let stepped = ExplicitCubicBezierCurve2::new(
            Vec2::ZERO,
            Vec2::new(0.0, 1.0),
            Vec2::new(2.0 / 3.0, 1.0),
            Vec2::ONE,
        );
        assert!(stepped.is_step());
        // Three points only: start, the jump, end.
        assert_eq!(stepped.get_points(16).len(), 3);
        // A LEFT step holds the *start's* y everywhere — the jump is at the far end, not here.
        // The Java returns `p0.y` for LEFT in both `getY` and `getPoint`.
        assert_eq!(stepped.get_y(0.25), 0.0);
        assert_eq!(stepped.get_y(0.75), 0.0);
        assert_eq!(stepped.get_point(0.75).y, 0.0);

        // The mirror on the *start* handle: collapsed x with a *lower* y is a RIGHT step, which
        // holds the end's y throughout.
        let right = ExplicitCubicBezierCurve2::new(
            Vec2::new(0.0, 1.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(2.0 / 3.0, 1.0),
            Vec2::ONE,
        );
        assert!(right.is_step());
        assert_eq!(right.get_y(0.25), 1.0);
        assert_eq!(right.get_y(0.75), 1.0);

        // ⚠️ The *end* handle's polarity is the opposite of the start handle's: a collapsed `c1`
        // sitting below `p1` is classified LEFT and holds `p0.y`. Counter-intuitive, but it is the
        // Java's, and a wire saved by it has to read back the same.
        let end_low = ExplicitCubicBezierCurve2::new(
            Vec2::ZERO,
            Vec2::new(1.0 / 3.0, 1.0),
            Vec2::new(1.0, 0.0),
            Vec2::ONE,
        );
        assert!(end_low.is_step());
        assert_eq!(end_low.get_y(0.25), 0.0);
        assert_eq!(end_low.get_y(0.75), 0.0);
    }

    #[test]
    fn a_backwards_curve_clamps_instead_of_dividing_by_a_negative() {
        let curve = ExplicitCubicBezierCurve2::new(
            Vec2::ONE,
            Vec2::splat(0.5),
            Vec2::splat(0.5),
            Vec2::ZERO,
        );
        // dx <= 0 collapses onto the end point rather than producing a NaN.
        assert_eq!(curve.get_point(0.5), Vec2::ZERO);
    }

    #[test]
    fn sampling_an_explicit_curve_stays_inside_its_span() {
        let curve = ExplicitCubicBezierCurve2::new(
            Vec2::new(2.0, 0.0),
            Vec2::new(-5.0, 1.0),
            Vec2::new(9.0, 1.0),
            Vec2::new(6.0, 0.0),
        );
        for point in curve.get_points(8) {
            assert!((2.0..=6.0).contains(&point.x), "x was {}", point.x);
        }
    }
}