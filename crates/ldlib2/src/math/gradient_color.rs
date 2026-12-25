//! `math.GradientColor` — two parallel key lists, one for alpha and one for rgb, sampled by `t`.
//!
//! The Java keeps `List<Vector2f> aP` (position, alpha) and `List<Vector4f> rgbP` (position, r, g,
//! b) side by side and interpolates each on its own, which is why a gradient can hold alpha and
//! colour keys at different positions. That shape is kept: merging them into one list of stops
//! would change what a file written by the Java means.

use glam::{Vec2, Vec3, Vec4};
use serde::{Deserialize, Serialize};

use crate::utils::ColorUtils;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradientColor {
    /// `(t, alpha)` keys, in insertion order — [`GradientColor::add_alpha`] keeps it sorted.
    pub alpha_keys: Vec<Vec2>,
    /// `(t, r, g, b)` keys, in insertion order.
    pub rgb_keys: Vec<Vec4>,
}

/// [`GradientColor::rgb_segment`] returning "before the first key".
const BEFORE: i32 = -1;
/// [`GradientColor::rgb_segment`] returning "after the last key".
const AFTER: i32 = -2;

impl Default for GradientColor {
    fn default() -> Self {
        Self {
            alpha_keys: vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0)],
            rgb_keys: vec![Vec4::new(0.0, 1.0, 1.0, 1.0), Vec4::splat(1.0)],
        }
    }
}

impl GradientColor {
    /// One key per colour, spread evenly across `0..=1`; a single colour sits at the midpoint, as
    /// in the Java.
    pub fn from_colors(colors: &[i32]) -> Self {
        let mut alpha_keys = Vec::with_capacity(colors.len());
        let mut rgb_keys = Vec::with_capacity(colors.len());
        if colors.len() == 1 {
            alpha_keys.push(Vec2::new(0.5, ColorUtils::alpha(colors[0])));
            rgb_keys.push(Vec4::new(
                0.5,
                ColorUtils::red(colors[0]),
                ColorUtils::green(colors[0]),
                ColorUtils::blue(colors[0]),
            ));
        } else {
            let span = colors.len().saturating_sub(1) as f32;
            for (i, &color) in colors.iter().enumerate() {
                let t = i as f32 / span;
                alpha_keys.push(Vec2::new(t, ColorUtils::alpha(color)));
                rgb_keys.push(Vec4::new(
                    t,
                    ColorUtils::red(color),
                    ColorUtils::green(color),
                    ColorUtils::blue(color),
                ));
            }
        }
        Self {
            alpha_keys,
            rgb_keys,
        }
    }

    /// The alpha at `t`. Outside the keys it holds the nearest end's value.
    pub fn get_alpha(&self, t: f32) -> f32 {
        let (Some(first), Some(last)) = (self.alpha_keys.first(), self.alpha_keys.last()) else {
            return 1.0;
        };
        let mut value = first.y;
        let mut found = t < first.x;
        if !found {
            for pair in self.alpha_keys.windows(2) {
                let (s, e) = (pair[0], pair[1]);
                if (s.x..=e.x).contains(&t) {
                    value = s.y * (e.x - t) / (e.x - s.x) + e.y * (t - s.x) / (e.x - s.x);
                    found = true;
                    break;
                }
            }
        }
        if !found {
            value = last.y;
        }
        value
    }

    /// The rgb at `t`, into `dest` or a fresh vector.
    pub fn get_rgb(&self, t: f32) -> Vec3 {
        let i = self.rgb_segment(t);
        let (Some(first), Some(last)) = (self.rgb_keys.first(), self.rgb_keys.last()) else {
            return Vec3::ZERO;
        };
        if i < 0 {
            let key = if i == BEFORE { first } else { last };
            return Vec3::new(key.y, key.z, key.w);
        }
        let s = self.rgb_keys[i as usize];
        let e = self.rgb_keys[i as usize + 1];
        Vec3::new(
            lerp(s.x, s.y, e.x, e.y, t),
            lerp(s.x, s.z, e.x, e.z, t),
            lerp(s.x, s.w, e.x, e.w, t),
        )
    }

    pub fn get_color(&self, t: f32) -> i32 {
        self.rgb_color(self.get_alpha(t), t)
    }

    /// As [`GradientColor::get_color`] with alpha pinned to 1.
    pub fn get_rgb_color(&self, t: f32) -> i32 {
        self.rgb_color(1.0, t)
    }

    /// The rgb key starting the segment `t` is in, or [`BEFORE`] / [`AFTER`] the keys.
    fn rgb_segment(&self, t: f32) -> i32 {
        let Some(first) = self.rgb_keys.first() else {
            return BEFORE;
        };
        if t < first.x {
            return BEFORE;
        }
        for (i, pair) in self.rgb_keys.windows(2).enumerate() {
            if (pair[0].x..=pair[1].x).contains(&t) {
                return i as i32;
            }
        }
        AFTER
    }

    fn rgb_color(&self, alpha: f32, t: f32) -> i32 {
        let i = self.rgb_segment(t);
        let (Some(first), Some(last)) = (self.rgb_keys.first(), self.rgb_keys.last()) else {
            return ColorUtils::color_f(alpha, 1.0, 1.0, 1.0);
        };
        if i < 0 {
            let key = if i == BEFORE { first } else { last };
            return ColorUtils::color_f(alpha, key.y, key.z, key.w);
        }
        let s = self.rgb_keys[i as usize];
        let e = self.rgb_keys[i as usize + 1];
        ColorUtils::color_f(
            alpha,
            lerp(s.x, s.y, e.x, e.y, t),
            lerp(s.x, s.z, e.x, e.z, t),
            lerp(s.x, s.w, e.x, e.w, t),
        )
    }

    /// Inserts an alpha key at `t`, keeping the list sorted, and returns its index.
    pub fn add_alpha(&mut self, t: f32, value: f32) -> usize {
        if self.alpha_keys.is_empty() {
            self.alpha_keys.push(Vec2::new(t, value));
            return 0;
        }
        if t < self.alpha_keys[0].x {
            self.alpha_keys.insert(0, Vec2::new(t, value));
            return 0;
        }
        for i in 0..self.alpha_keys.len() - 1 {
            if (self.alpha_keys[i].x..=self.alpha_keys[i + 1].x).contains(&t) {
                self.alpha_keys.insert(i + 1, Vec2::new(t, value));
                return i + 1;
            }
        }
        self.alpha_keys.push(Vec2::new(t, value));
        self.alpha_keys.len() - 1
    }

    /// As [`GradientColor::add_alpha`] for an rgb key.
    pub fn add_rgb(&mut self, t: f32, r: f32, g: f32, b: f32) -> usize {
        if self.rgb_keys.is_empty() {
            self.rgb_keys.push(Vec4::new(t, r, g, b));
            return 0;
        }
        if t < self.rgb_keys[0].x {
            self.rgb_keys.insert(0, Vec4::new(t, r, g, b));
            return 0;
        }
        for i in 0..self.rgb_keys.len() - 1 {
            if (self.rgb_keys[i].x..=self.rgb_keys[i + 1].x).contains(&t) {
                self.rgb_keys.insert(i + 1, Vec4::new(t, r, g, b));
                return i + 1;
            }
        }
        self.rgb_keys.push(Vec4::new(t, r, g, b));
        self.rgb_keys.len() - 1
    }
}

fn lerp(start_t: f32, start: f32, end_t: f32, end: f32, t: f32) -> f32 {
    start * (end_t - t) / (end_t - start_t) + end * (t - start_t) / (end_t - start_t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_default_gradient_is_flat_white() {
        let gradient = GradientColor::default();
        assert_eq!(gradient.get_alpha(0.5), 1.0);
        assert_eq!(gradient.get_rgb_color(0.5), (0xffffffffu32) as i32);
    }

    #[test]
    fn a_two_stop_gradient_blends() {
        let gradient = GradientColor {
            rgb_keys: vec![Vec4::new(0.0, 0.0, 0.0, 0.0), Vec4::new(1.0, 1.0, 1.0, 1.0)],
            ..Default::default()
        };
        assert_eq!(gradient.get_rgb(0.0), Vec3::ZERO);
        assert_eq!(gradient.get_rgb(1.0), Vec3::ONE);
        let middle = gradient.get_rgb(0.5);
        assert!((middle.x - 0.5).abs() < 1e-5);
    }

    #[test]
    fn keys_outside_the_range_hold_the_nearest_end() {
        let gradient = GradientColor::from_colors(&[(0xffff0000u32) as i32, (0xff0000ffu32) as i32]);
        assert_eq!(gradient.get_rgb_color(-1.0), gradient.get_rgb_color(0.0));
        assert_eq!(gradient.get_rgb_color(2.0), gradient.get_rgb_color(1.0));
    }

    #[test]
    fn a_single_colour_sits_at_the_midpoint() {
        let gradient = GradientColor::from_colors(&[(0xff00ff00u32) as i32]);
        assert_eq!(gradient.alpha_keys[0].x, 0.5);
        assert_eq!(gradient.rgb_keys[0].y, ColorUtils::red((0xff00ff00u32) as i32));
    }

    #[test]
    fn added_keys_stay_sorted() {
        let mut gradient = GradientColor::default();
        let index = gradient.add_alpha(0.25, 0.5);
        assert_eq!(index, 1);
        assert_eq!(gradient.alpha_keys[1], Vec2::new(0.25, 0.5));
        let index = gradient.add_alpha(-0.5, 0.25);
        assert_eq!(index, 0);
        assert_eq!(gradient.alpha_keys[0].x, -0.5);
    }
}