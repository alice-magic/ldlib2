//! `com.lowdragmc.lowdraglib2.math` — the values the rest of the library is built out of.
//!
//! joml's `Vector2f`/`Vector3f`/`Vector4f`/`Quaternionf`/`Matrix4f` become [`glam`]'s equivalents,
//! which are the same layouts with the same names minus the `f` suffix. Mojang's `Codec` and
//! `StreamCodec` become serde's `Serialize`/`Deserialize`: one representation instead of two, because
//! Rust has no separate binary wire format to keep in step.

pub mod curve;
pub mod gradient_color;
pub mod hdr_color;
pub mod interpolate;
pub mod noise;
pub mod position;
pub mod positioned_rect;
pub mod range;
pub mod ray;
pub mod rect;
pub mod size;
pub mod transform;

pub use curve::{CubicBezierCurve2, CubicBezierCurve3, Curve, ExplicitCubicBezierCurve2};
pub use gradient_color::GradientColor;
pub use hdr_color::HDRColor;
pub use interpolate::{Eases, IEase, Interpolator};
pub use noise::PerlinNoise;
pub use position::Position;
pub use positioned_rect::PositionedRect;
pub use range::Range;
pub use ray::{Ray, INFINITE_LENGTH};
pub use rect::Rect;
pub use size::Size;
pub use transform::{ITransform, Transform};

/// `Interpolations` — the polynomial basis the curves evaluate with.
///
/// Ported verbatim, including the fact that it computes in `f64` while the curves store `f32`
/// control points: the cast happens at the boundary, as in the Java.
pub mod interpolations {
    /// Catmull-Rom through `p1` towards `p2`, parameterised by `t`.
    pub fn catmull_rom(t: f64, p0: f64, p1: f64, p2: f64, p3: f64) -> f64 {
        let v0 = (p2 - p0) * 0.5;
        let v1 = (p3 - p1) * 0.5;
        let t2 = t * t;
        let t3 = t * t2;
        (2.0 * p1 - 2.0 * p2 + v0 + v1) * t3 + (-3.0 * p1 + 3.0 * p2 - 2.0 * v0 - v1) * t2 + v0 * t + p1
    }

    /// The three Bernstein basis polynomials of a quadratic Bezier, separately, because the editor
    /// draws each control point's contribution on its own.
    pub fn quadratic_bezier_p0(t: f64, p: f64) -> f64 {
        let k = 1.0 - t;
        k * k * p
    }
    pub fn quadratic_bezier_p1(t: f64, p: f64) -> f64 {
        2.0 * (1.0 - t) * t * p
    }
    pub fn quadratic_bezier_p2(t: f64, p: f64) -> f64 {
        t * t * p
    }

    pub fn quadratic_bezier(t: f64, p0: f64, p1: f64, p2: f64) -> f64 {
        quadratic_bezier_p0(t, p0) + quadratic_bezier_p1(t, p1) + quadratic_bezier_p2(t, p2)
    }

    pub fn cubic_bezier_p0(t: f64, p: f64) -> f64 {
        let k = 1.0 - t;
        k * k * k * p
    }
    pub fn cubic_bezier_p1(t: f64, p: f64) -> f64 {
        let k = 1.0 - t;
        3.0 * k * k * t * p
    }
    pub fn cubic_bezier_p2(t: f64, p: f64) -> f64 {
        let k = 1.0 - t;
        3.0 * k * t * t * p
    }
    pub fn cubic_bezier_p3(t: f64, p: f64) -> f64 {
        t * t * t * p
    }

    pub fn cubic_bezier(t: f64, p0: f64, p1: f64, p2: f64, p3: f64) -> f64 {
        cubic_bezier_p0(t, p0) + cubic_bezier_p1(t, p1) + cubic_bezier_p2(t, p2) + cubic_bezier_p3(t, p3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cubic_bezier_reproduces_the_java_basis() {
        // CubicBezier(0.5, 0, 1/3, 2/3, 1) is the identity at every t it is symmetric about.
        assert!((interpolations::cubic_bezier(0.5, 0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0) - 0.5).abs() < 1e-12);
        assert_eq!(interpolations::cubic_bezier(0.0, 7.0, 1.0, 2.0, 3.0), 7.0);
        assert_eq!(interpolations::cubic_bezier(1.0, 7.0, 1.0, 2.0, 3.0), 3.0);
        assert_eq!(interpolations::quadratic_bezier(0.0, 4.0, 5.0, 6.0), 4.0);
        assert_eq!(interpolations::quadratic_bezier(1.0, 4.0, 5.0, 6.0), 6.0);
    }
}