//! `math.HDRColor` — an LDR base colour plus a linear intensity multiplier on its rgb.
//!
//! **The convention, which everything else follows:** [`HDRColor::to_vec4`] returns
//! `(r * i, g * i, b * i, a)` — the intensity is *premultiplied* into rgb, so a shader consumes the
//! value as plain `.rgba` and must not multiply by alpha again. Because the pair `(base, intensity)`
//! cannot be recovered from a premultiplied vector, anything that has to round-trip an authored
//! value stores an [`HDRColor`]; anything that only needs the final colour can rebuild an
//! equivalent one with [`HDRColor::from_premultiplied`].

use glam::Vec4;
use serde::{Deserialize, Serialize};

use crate::utils::ColorUtils;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HDRColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
    /// Linear multiplier on rgb; never negative — [`HDRColor::new`] clamps it.
    pub intensity: f32,
}

impl Default for HDRColor {
    fn default() -> Self {
        Self::white()
    }
}

impl HDRColor {
    pub fn new(r: f32, g: f32, b: f32, a: f32, intensity: f32) -> Self {
        Self {
            r,
            g,
            b,
            a,
            intensity: intensity.max(0.0),
        }
    }

    pub fn white() -> Self {
        Self::new(1.0, 1.0, 1.0, 1.0, 1.0)
    }

    pub fn black() -> Self {
        Self::new(0.0, 0.0, 0.0, 1.0, 1.0)
    }

    /// An LDR colour, i.e. intensity 1.
    pub fn from_argb(argb: i32) -> Self {
        Self::new(
            ColorUtils::red(argb),
            ColorUtils::green(argb),
            ColorUtils::blue(argb),
            ColorUtils::alpha(argb),
            1.0,
        )
    }

    /// Recovers a `(base, intensity)` pair from an already-premultiplied vector, using the
    /// canonicalisation Unity's HDR colour field uses: if `max(rgb) > 1` the colour is `rgb / m` at
    /// intensity `m`, otherwise it is `rgb` at intensity 1.
    ///
    /// Idempotent, and always reproduces the same premultiplied value — but not a faithful inverse
    /// of an arbitrary authored pair. Intensities below 1 are not representable, so
    /// `(0.5, 0.25, 0) @ 2` comes back as `(1, 0.5, 0) @ 1`. Identical pixels, normalised state.
    pub fn from_premultiplied(r: f32, g: f32, b: f32, a: f32) -> Self {
        let max = r.max(g).max(b);
        if max > 1.0 {
            Self::new(r / max, g / max, b / max, a, max)
        } else {
            Self::new(r, g, b, a, 1.0)
        }
    }

    pub fn set(&mut self, r: f32, g: f32, b: f32, a: f32, intensity: f32) {
        *self = Self::new(r, g, b, a, intensity);
    }

    pub fn set_intensity(&mut self, intensity: f32) {
        self.intensity = intensity.max(0.0);
    }

    pub fn with_intensity(&self, intensity: f32) -> HDRColor {
        Self::new(self.r, self.g, self.b, self.a, intensity)
    }

    /// The base colour's packed ARGB, intensity **not** applied — for driving a colour picker.
    pub fn base_argb(&self) -> i32 {
        Self::pack(self.a, self.r, self.g, self.b)
    }

    /// The final colour, intensity premultiplied into rgb. This is the shader-facing value.
    pub fn to_vec4(&self) -> Vec4 {
        Vec4::new(self.r * self.intensity, self.g * self.intensity, self.b * self.intensity, self.a)
    }

    /// As [`HDRColor::to_vec4`] with alpha forced to 1 — the form used for "HDR emission offset"
    /// uniforms, where pinning alpha keeps shaders written against the older `rgb * a` encoding
    /// numerically identical.
    pub fn to_vec4_opaque(&self) -> Vec4 {
        Vec4::new(self.r * self.intensity, self.g * self.intensity, self.b * self.intensity, 1.0)
    }

    /// The un-premultiplied `(r, g, b, a)`; this is what serialisation persists.
    pub fn to_raw_vec4(&self) -> Vec4 {
        Vec4::new(self.r, self.g, self.b, self.a)
    }

    /// The final colour clamped down to packed ARGB — the LDR fallback for legacy consumers.
    pub fn to_argb(&self) -> i32 {
        Self::pack(self.a, self.r * self.intensity, self.g * self.intensity, self.b * self.intensity)
    }

    /// Rounds rather than truncating, so `from_argb(x).to_argb() == x` exactly. `ColorUtils`
    /// truncates, and the gradient stop editor would otherwise drift a little per edit.
    fn pack(a: f32, r: f32, g: f32, b: f32) -> i32 {
        let round = |value: f32| (value * 255.0).round().clamp(0.0, 255.0) as i32;
        (round(a) << 24) | (round(r) << 16) | (round(g) << 8) | round(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intensity_is_premultiplied_into_rgb() {
        let color = HDRColor::new(0.5, 0.25, 0.0, 1.0, 2.0);
        assert_eq!(color.to_vec4(), Vec4::new(1.0, 0.5, 0.0, 1.0));
        // Opaque pins alpha, which is already 1 here, so both readings coincide.
        assert_eq!(color.to_vec4_opaque(), color.to_vec4());
    }

    #[test]
    fn argb_round_trips_exactly() {
        for argb in [(0xffffffffu32) as i32, (0x80123456u32) as i32, (0xff00ff00u32) as i32, (0x00000000u32) as i32] {
            assert_eq!(HDRColor::from_argb(argb).to_argb(), argb, "{argb:#x}");
        }
    }

    #[test]
    fn premultiplied_canonicalisation_is_idempotent() {
        let once = HDRColor::from_premultiplied(2.0, 1.0, 0.0, 1.0);
        assert_eq!(once.intensity, 2.0);
        let twice = HDRColor::from_premultiplied(
            once.to_vec4().x,
            once.to_vec4().y,
            once.to_vec4().z,
            once.a,
        );
        assert_eq!(once.to_vec4(), twice.to_vec4());
        // Below 1 there is nothing to recover, so the base survives untouched.
        let low = HDRColor::from_premultiplied(0.5, 0.25, 0.0, 1.0);
        assert_eq!(low.intensity, 1.0);
    }

    #[test]
    fn a_negative_intensity_is_clamped() {
        assert_eq!(HDRColor::new(1.0, 1.0, 1.0, 1.0, -3.0).intensity, 0.0);
    }
}