//! `utils.ColorUtils` — packed ARGB integers and the conversions around them.
//!
//! A colour here is an `i32` exactly as in Java, where the top byte is alpha and the sign is
//! meaningless: every accessor masks with `0xff` and every packer shifts, so `0xFFFFFFFF` and `-1`
//! are the same white.
//!
//! **Deviation.** The Java random helpers read a static `LDLib2.RANDOM`. Here they take the
//! generator as an argument, because a library function that silently advances shared state is the
//! thing that makes a test flaky, and the crate has no other use for a global.

use glam::Vec4;

use super::Rng;

pub struct ColorUtils;

impl ColorUtils {
    // ---- component access ----

    /// `alpha(color)` — 0..1.
    pub fn alpha(color: i32) -> f32 {
        ((color >> 24) & 0xff) as f32 / 255.0
    }
    pub fn red(color: i32) -> f32 {
        ((color >> 16) & 0xff) as f32 / 255.0
    }
    pub fn green(color: i32) -> f32 {
        ((color >> 8) & 0xff) as f32 / 255.0
    }
    pub fn blue(color: i32) -> f32 {
        (color & 0xff) as f32 / 255.0
    }

    /// `alphaI(color)` — 0..255.
    pub fn alpha_i(color: i32) -> i32 {
        (color >> 24) & 0xff
    }
    pub fn red_i(color: i32) -> i32 {
        (color >> 16) & 0xff
    }
    pub fn green_i(color: i32) -> i32 {
        (color >> 8) & 0xff
    }
    pub fn blue_i(color: i32) -> i32 {
        color & 0xff
    }

    // ---- packing ----

    /// Packs 0..255 channels. Only the upper bound is clamped, as in Java: a negative channel
    /// wraps through the shift rather than being caught.
    pub fn color(alpha: i32, red: i32, green: i32, blue: i32) -> i32 {
        let alpha = alpha.min(255);
        let red = red.min(255);
        let green = green.min(255);
        let blue = blue.min(255);
        (alpha << 24) | (red << 16) | (green << 8) | blue
    }

    /// `color(float, float, float, float)` — truncates, it does not round.
    pub fn color_f(alpha: f32, red: f32, green: f32, blue: f32) -> i32 {
        Self::color(
            (alpha * 255.0) as i32,
            (red * 255.0) as i32,
            (green * 255.0) as i32,
            (blue * 255.0) as i32,
        )
    }

    /// `color(double, double, double, double)`.
    pub fn color_d(alpha: f64, red: f64, green: f64, blue: f64) -> i32 {
        Self::color(
            (alpha * 255.0) as i32,
            (red * 255.0) as i32,
            (green * 255.0) as i32,
            (blue * 255.0) as i32,
        )
    }

    /// `fromVector4f` — the vector is `(r, g, b, a)`, matching [`Self::to_vec4`].
    pub fn from_vec4(color: Vec4) -> i32 {
        Self::color_f(color.w, color.x, color.y, color.z)
    }

    pub fn to_vec4(color: i32) -> Vec4 {
        Vec4::new(
            Self::red(color),
            Self::green(color),
            Self::blue(color),
            Self::alpha(color),
        )
    }

    // ---- random ----

    pub fn random_color(rng: &mut Rng, min_r: i32, max_r: i32, min_g: i32, max_g: i32, min_b: i32, max_b: i32) -> i32 {
        0xff00_0000u32 as i32
            | (min_r + rng.next_i32_below(max_r + 1 - min_r)) << 16
            | (min_g + rng.next_i32_below(max_g + 1 - min_g)) << 8
            | (min_b + rng.next_i32_below(max_b + 1 - min_b))
    }

    /// The eight-bound overload. Note the Java reads `maxA + 1 - minA` for the alpha draw but
    /// still shifts `minR` into the red slot — reproduced here rather than corrected, because
    /// callers that pass equal bounds never notice and one that does would change colour.
    ///
    /// Nine arguments is the Java's shape; bundling them into a range struct would be a second API
    /// for no caller's benefit.
    #[allow(clippy::too_many_arguments)]
    pub fn random_color_a(
        rng: &mut Rng,
        min_a: i32,
        max_a: i32,
        min_r: i32,
        max_r: i32,
        min_g: i32,
        max_g: i32,
        min_b: i32,
        max_b: i32,
    ) -> i32 {
        (min_r + rng.next_i32_below(max_a + 1 - min_a)) << 24
            | (min_r + rng.next_i32_below(max_r + 1 - min_r)) << 16
            | (min_g + rng.next_i32_below(max_g + 1 - min_g)) << 8
            | (min_b + rng.next_i32_below(max_b + 1 - min_b))
    }

    /// A random colour between two colours, per channel.
    pub fn random_color_between(rng: &mut Rng, color_a: i32, color_b: i32) -> i32 {
        Self::random_color_a(
            rng,
            Self::alpha_i(color_a).min(Self::alpha_i(color_b)),
            Self::alpha_i(color_a).max(Self::alpha_i(color_b)),
            Self::red_i(color_a).min(Self::red_i(color_b)),
            Self::red_i(color_a).max(Self::red_i(color_b)),
            Self::green_i(color_a).min(Self::green_i(color_b)),
            Self::green_i(color_a).max(Self::green_i(color_b)),
            Self::blue_i(color_a).min(Self::blue_i(color_b)),
            Self::blue_i(color_a).max(Self::blue_i(color_b)),
        )
    }

    pub fn random_color_full(rng: &mut Rng) -> i32 {
        Self::random_color(rng, 0, 255, 0, 255, 0, 255)
    }

    // ---- blending ----

    /// The mean of any number of colours, ignoring alpha.
    pub fn average_color(colors: &[i32]) -> i32 {
        let mut r = 0;
        let mut g = 0;
        let mut b = 0;
        for &color in colors {
            r += (color >> 16) & 0xff;
            g += (color >> 8) & 0xff;
            b += color & 0xff;
        }
        let n = colors.len().max(1) as i32;
        ((r / n) << 16) | ((g / n) << 8) | (b / n)
    }

    /// Photoshop's soft-light blend, with both layers' alpha folded in.
    pub fn soft_light_blend(bg: f64, fg: f64, alpha_bg: f64, alpha_fg: f64) -> f64 {
        let new_color = if fg <= 0.5 {
            2.0 * bg * fg + bg * bg * (1.0 - 2.0 * fg)
        } else {
            bg.sqrt() * (2.0 * fg - 1.0) + 2.0 * bg * (1.0 - fg)
        };
        alpha_fg * new_color + alpha_bg * (1.0 - alpha_fg) * new_color
    }

    /// Linear blend in sRGB.
    pub fn blend_rgb_color(from: i32, to: i32, lerp: f32) -> i32 {
        Self::color_f(
            lerp_f32(lerp, Self::alpha(from), Self::alpha(to)),
            lerp_f32(lerp, Self::red(from), Self::red(to)),
            lerp_f32(lerp, Self::green(from), Self::green(to)),
            lerp_f32(lerp, Self::blue(from), Self::blue(to)),
        )
    }

    /// Blend in OKLAB, which keeps a hue sweep from going through grey. Alpha blends linearly.
    pub fn blend_oklab_color(from: i32, to: i32, lerp: f32) -> i32 {
        let from_linear = [
            Self::red_i(from) as f64 / 255.0,
            Self::green_i(from) as f64 / 255.0,
            Self::blue_i(from) as f64 / 255.0,
        ];
        let to_linear = [
            Self::red_i(to) as f64 / 255.0,
            Self::green_i(to) as f64 / 255.0,
            Self::blue_i(to) as f64 / 255.0,
        ];
        let from_oklab = Self::rgb_to_oklab(&from_linear);
        let to_oklab = Self::rgb_to_oklab(&to_linear);
        let result = [
            from_oklab[0] + (to_oklab[0] - from_oklab[0]) * lerp as f64,
            from_oklab[1] + (to_oklab[1] - from_oklab[1]) * lerp as f64,
            from_oklab[2] + (to_oklab[2] - from_oklab[2]) * lerp as f64,
        ];
        let rgb = Self::oklab_to_rgb(&result);
        let r = (rgb[0] * 255.0).round().clamp(0.0, 255.0) as i32;
        let g = (rgb[1] * 255.0).round().clamp(0.0, 255.0) as i32;
        let b = (rgb[2] * 255.0).round().clamp(0.0, 255.0) as i32;
        let fa = Self::alpha_i(from) as f64;
        let ta = Self::alpha_i(to) as f64;
        let a = (fa + (ta - fa) * lerp as f64).clamp(0.0, 255.0) as i32;
        (a << 24) | (r << 16) | (g << 8) | b
    }

    pub fn add_color(a: i32, b: i32) -> i32 {
        Self::color_f(
            Self::alpha(a) + Self::alpha(b),
            Self::red(a) + Self::red(b),
            Self::green(a) + Self::green(b),
            Self::blue(a) + Self::blue(b),
        )
    }

    pub fn sub_color(a: i32, b: i32) -> i32 {
        Self::color_f(
            Self::alpha(a) - Self::alpha(b),
            Self::red(a) - Self::red(b),
            Self::green(a) - Self::green(b),
            Self::blue(a) - Self::blue(b),
        )
    }

    pub fn mul_color(a: i32, b: i32) -> i32 {
        Self::color_f(
            Self::alpha(a) * Self::alpha(b),
            Self::red(a) * Self::red(b),
            Self::green(a) * Self::green(b),
            Self::blue(a) * Self::blue(b),
        )
    }

    // ---- HSB / HSL / OKLAB ----

    pub fn hsb_to_rgb(hue: f32, saturation: f32, brightness: f32, alpha: f32) -> i32 {
        let (r, g, b);
        if saturation == 0.0 {
            let v = (brightness * 255.0 + 0.5) as i32;
            r = v;
            g = v;
            b = v;
        } else {
            let h = (hue - hue.floor()) * 6.0;
            let f = h - h.floor();
            let p = brightness * (1.0 - saturation);
            let q = brightness * (1.0 - saturation * f);
            let t = brightness * (1.0 - saturation * (1.0 - f));
            let bright = (brightness * 255.0 + 0.5) as i32;
            match h as i32 {
                0 => {
                    r = bright;
                    g = (t * 255.0 + 0.5) as i32;
                    b = (p * 255.0 + 0.5) as i32;
                }
                1 => {
                    r = (q * 255.0 + 0.5) as i32;
                    g = bright;
                    b = (p * 255.0 + 0.5) as i32;
                }
                2 => {
                    r = (p * 255.0 + 0.5) as i32;
                    g = bright;
                    b = (t * 255.0 + 0.5) as i32;
                }
                3 => {
                    r = (p * 255.0 + 0.5) as i32;
                    g = (q * 255.0 + 0.5) as i32;
                    b = bright;
                }
                4 => {
                    r = (t * 255.0 + 0.5) as i32;
                    g = (p * 255.0 + 0.5) as i32;
                    b = bright;
                }
                _ => {
                    r = bright;
                    g = (p * 255.0 + 0.5) as i32;
                    b = (q * 255.0 + 0.5) as i32;
                }
            }
        }
        ((alpha * 255.0) as i32) << 24 | (r << 16) | (g << 8) | b
    }

    /// `[hue, saturation, brightness]`, all in 0..1.
    pub fn rgb_to_hsb(color: i32) -> [f32; 3] {
        let r = Self::red_i(color);
        let g = Self::green_i(color);
        let b = Self::blue_i(color);

        let cmax = r.max(g).max(b);
        let cmin = r.min(g).min(b);

        let brightness = cmax as f32 / 255.0;
        let saturation = if cmax != 0 {
            (cmax - cmin) as f32 / cmax as f32
        } else {
            0.0
        };
        let mut hue = if saturation == 0.0 {
            0.0
        } else {
            let span = (cmax - cmin) as f32;
            let redc = (cmax - r) as f32 / span;
            let greenc = (cmax - g) as f32 / span;
            let bluec = (cmax - b) as f32 / span;
            let mut h = if r == cmax {
                bluec - greenc
            } else if g == cmax {
                2.0 + redc - bluec
            } else {
                4.0 + greenc - redc
            };
            h /= 6.0;
            if h < 0.0 {
                h += 1.0;
            }
            h
        };
        // `hue` is only ever assigned above; the binding exists so the branch reads like the Java.
        let _ = &mut hue;
        [hue, saturation, brightness]
    }

    pub fn rgb_to_oklab(rgb: &[f64; 3]) -> [f64; 3] {
        let l = 0.4122214708 * rgb[0] + 0.5363325363 * rgb[1] + 0.0514459929 * rgb[2];
        let m = 0.2119034982 * rgb[0] + 0.6806995451 * rgb[1] + 0.1073969566 * rgb[2];
        let s = 0.0883024619 * rgb[0] + 0.2817188376 * rgb[1] + 0.6299787005 * rgb[2];
        let (l, m, s) = (l.cbrt(), m.cbrt(), s.cbrt());
        [
            0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
            1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
            0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
        ]
    }

    pub fn oklab_to_rgb(oklab: &[f64; 3]) -> [f64; 3] {
        let l = oklab[0] + 0.3963377774 * oklab[1] + 0.2158037573 * oklab[2];
        let m = oklab[0] - 0.1055613458 * oklab[1] - 0.0638541728 * oklab[2];
        let s = oklab[0] - 0.0894841775 * oklab[1] - 1.2914855480 * oklab[2];
        let (l, m, s) = (l * l * l, m * m * m, s * s * s);
        [
            4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
            -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
            -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
        ]
    }

    pub fn rgb_to_hsl(rgb: &[f64; 3]) -> [f64; 3] {
        let (r, g, b) = (rgb[0], rgb[1], rgb[2]);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) / 2.0;
        if (max - min).abs() < f64::EPSILON {
            return [0.0, 0.0, l];
        }
        let d = max - min;
        let s = if l > 0.5 {
            d / (2.0 - max - min)
        } else {
            d / (max + min)
        };
        let mut h = if max == r {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        h /= 6.0;
        [h, s, l]
    }

    pub fn hsl_to_rgb(hsl: &[f64; 3]) -> [f64; 3] {
        let (h, s, l) = (hsl[0], hsl[1], hsl[2]);
        if s == 0.0 {
            return [l, l, l];
        }
        let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
        let p = 2.0 * l - q;
        [
            Self::hue_to_rgb(p, q, h + 1.0 / 3.0),
            Self::hue_to_rgb(p, q, h),
            Self::hue_to_rgb(p, q, h - 1.0 / 3.0),
        ]
    }

    fn hue_to_rgb(p: f64, q: f64, mut t: f64) -> f64 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            return p + (q - p) * 6.0 * t;
        }
        if t < 1.0 / 2.0 {
            return q;
        }
        if t < 2.0 / 3.0 {
            return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
        }
        p
    }

    // ---- CSS text ----

    /// Parses `#RGB`, `#RRGGBB`, `#AARRGGBB`, `rgb(r, g, b)` and `rgba(r, g, b, a)`.
    /// Anything else — including a malformed number — is `None`, never a panic.
    pub fn parse_color(value: &str) -> Option<i32> {
        let value = value.trim();
        if value.is_empty() {
            return None;
        }
        let value = value.to_ascii_lowercase();

        if let Some(hex) = value.strip_prefix('#') {
            // A hex colour is ASCII by definition. Without this, "#é1" has a three-byte length and
            // reaches the #RGB arm, where slicing one byte lands inside the character.
            if !hex.is_ascii() {
                return None;
            }
            return match hex.len() {
                3 => {
                    // #RGB expands each nibble by repeating it: F becomes FF.
                    let expand = |c: u8| (c as i32) * 17;
                    let r = expand(u8::from_str_radix(&hex[0..1], 16).ok()?);
                    let g = expand(u8::from_str_radix(&hex[1..2], 16).ok()?);
                    let b = expand(u8::from_str_radix(&hex[2..3], 16).ok()?);
                    Some(0xff00_0000u32 as i32 | (r << 16) | (g << 8) | b)
                }
                6 => {
                    let rgb = i32::from_str_radix(hex, 16).ok()?;
                    Some(0xff00_0000u32 as i32 | rgb)
                }
                // #AARRGGBB: parsed as u64 and truncated, exactly as the Java's
                // `(int) (Long.parseLong(hex, 16) & 0xFFFFFFFFL)` does, so a value above
                // `0x7fff_ffff` wraps instead of failing.
                8 => u64::from_str_radix(hex, 16).ok().map(|v| v as u32 as i32),
                _ => None,
            };
        }

        if let Some(inner) = value.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
            let parts: Vec<&str> = inner.split(',').collect();
            if parts.len() != 3 {
                return None;
            }
            let r = Self::parse_color_component(parts[0])?;
            let g = Self::parse_color_component(parts[1])?;
            let b = Self::parse_color_component(parts[2])?;
            return Some(0xff00_0000u32 as i32 | (r << 16) | (g << 8) | b);
        }

        if let Some(inner) = value.strip_prefix("rgba(").and_then(|s| s.strip_suffix(')')) {
            let parts: Vec<&str> = inner.split(',').collect();
            if parts.len() != 4 {
                return None;
            }
            let r = Self::parse_color_component(parts[0])?;
            let g = Self::parse_color_component(parts[1])?;
            let b = Self::parse_color_component(parts[2])?;
            let alpha: f32 = parts[3].trim().parse().ok()?;
            if !(0.0..=1.0).contains(&alpha) {
                return None;
            }
            let a = (alpha * 255.0).round() as i32;
            return Some((a << 24) | (r << 16) | (g << 8) | b);
        }
        // `rgb(...)`/`rgba(...)` with a bad component already returned None above; anything else
        // that reached here is a form this parser does not know.
        None
    }

    /// A 0..255 channel, or `None` when it is not one — the Java signals that with `-1`, which a
    /// caller could otherwise mistake for a real black channel.
    fn parse_color_component(component: &str) -> Option<i32> {
        let value: i32 = component.trim().parse().ok()?;
        (0..=255).contains(&value).then_some(value)
    }
}

fn lerp_f32(delta: f32, start: f32, end: f32) -> f32 {
    start + (end - start) * delta
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components_round_trip_through_packing() {
        let color = ColorUtils::color(0x12, 0x34, 0x56, 0x78);
        assert_eq!(ColorUtils::alpha_i(color), 0x12);
        assert_eq!(ColorUtils::red_i(color), 0x34);
        assert_eq!(ColorUtils::green_i(color), 0x56);
        assert_eq!(ColorUtils::blue_i(color), 0x78);
        assert!((ColorUtils::alpha(color) - 0x12 as f32 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn vec4_and_argb_are_each_others_inverse() {
        let color = (0x80ff8000u32) as i32;
        assert_eq!(ColorUtils::from_vec4(ColorUtils::to_vec4(color)), color);
    }

    #[test]
    fn css_colors_parse() {
        assert_eq!(ColorUtils::parse_color("#fff"), Some((0xffffffffu32) as i32));
        assert_eq!(ColorUtils::parse_color("#F0A"), Some((0xffff00aau32) as i32));
        assert_eq!(ColorUtils::parse_color("#123456"), Some((0xff123456u32) as i32));
        assert_eq!(ColorUtils::parse_color("#80123456"), Some((0x80123456u32) as i32));
        assert_eq!(ColorUtils::parse_color("rgb(1, 2, 3)"), Some((0xff010203u32) as i32));
        assert_eq!(ColorUtils::parse_color("rgba(1,2,3,0.5)"), Some((0x80010203u32) as i32));
        assert_eq!(ColorUtils::parse_color("rgb(1, 2)"), None);
        assert_eq!(ColorUtils::parse_color("rgba(1,2,3,2)"), None);
        assert_eq!(ColorUtils::parse_color("rebeccapurple"), None);
        assert_eq!(ColorUtils::parse_color(""), None);
        // "#é1" is three bytes but two characters. It used to reach the #RGB arm and slice inside
        // the character, panicking rather than rejecting.
        assert_eq!(ColorUtils::parse_color("#é1"), None);
        assert_eq!(ColorUtils::parse_color("#1234é6"), None);
    }

    #[test]
    fn hsb_round_trips() {
        for color in [(0xffff0000u32) as i32, (0xff00ff00u32) as i32, (0xff0000ffu32) as i32, (0xff123456u32) as i32] {
            let [h, s, b] = ColorUtils::rgb_to_hsb(color);
            let back = ColorUtils::hsb_to_rgb(h, s, b, 1.0);
            assert!(
                (ColorUtils::red_i(back) - ColorUtils::red_i(color)).abs() <= 1
                    && (ColorUtils::green_i(back) - ColorUtils::green_i(color)).abs() <= 1
                    && (ColorUtils::blue_i(back) - ColorUtils::blue_i(color)).abs() <= 1,
                "{color:#x} came back as {back:#x}"
            );
        }
    }

    /// The two colour spaces, each round-tripped. They land at different precisions and the test
    /// says so rather than picking one tolerance for both.
    #[test]
    fn oklab_and_hsl_convert_back() {
        // OKLAB's matrices are rounded to ten decimals in the Java, and the cbrt/cube pair then
        // amplifies that: measured worst case is ~2.6e-7 across a sweep of inputs, so 1e-6 is the
        // honest bound and anything tighter would be pinning a float artefact.
        for rgb in [[0.8, 0.2, 0.4], [0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.1, 0.9, 0.5]] {
            let back = ColorUtils::oklab_to_rgb(&ColorUtils::rgb_to_oklab(&rgb));
            for (a, b) in rgb.iter().zip(back) {
                assert!((a - b).abs() < 1e-6, "{a} came back as {b}");
            }
        }
        // HSL has no such rounding — it is exact to the last bit but for the divide-by-six.
        for rgb in [[0.8, 0.2, 0.4], [0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.1, 0.9, 0.5]] {
            let back = ColorUtils::hsl_to_rgb(&ColorUtils::rgb_to_hsl(&rgb));
            for (a, b) in rgb.iter().zip(back) {
                assert!((a - b).abs() < 1e-12, "{a} came back as {b}");
            }
        }
    }

    #[test]
    fn averaging_ignores_alpha() {
        // Red and blue average to a mid red-blue, with the alpha channel dropped entirely — the
        // Java returns `(r / n) << 16 | (g / n) << 8 | (b / n)`, which leaves alpha at zero.
        // Each channel is carried by one of the two inputs, so both halves land on 0x7f.
        assert_eq!(
            ColorUtils::average_color(&[(0xffff0000u32) as i32, (0xff0000ffu32) as i32]),
            (0x007f007fu32) as i32
        );
        assert_eq!(
            ColorUtils::alpha_i(ColorUtils::average_color(&[(0xff112233u32) as i32])),
            0x00
        );
    }
}