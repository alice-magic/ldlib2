//! `GradientColorTest` — a gradient, against what LDLib2 2.2.48.3 computed, bit for bit.
//!
//! `getRGB(t, dest)` is there to allocate nothing, and [`GradientColor::get_rgb`] allocates nothing. What is left
//! of Java's test is that it is still the old arithmetic, NaN and all, and that the colours are made of it.
//!
//! The numbers are from this crate's [`Rng`] and not from `java.util.Random`. Any will do.
//!
//! The gradients of Java's test have keys of their own, and so it says nothing about a new one. Looking for why
//! found that ours had both of its colours at 1, and none at 0: at 1 it was no colour at all. And one made of no
//! colours was an overflow, where Java's is only empty. Both are fixed, and the last two tests here are for them.

use glam::{Vec2, Vec3, Vec4};
use ldlib2::math::GradientColor;
use ldlib2::utils::{ColorUtils, Rng};

/// `previousRGB` — "getRGB as 2.2.48.3 computed it".
fn previous(gradient: &GradientColor, t: f32) -> Vec3 {
    let keys = &gradient.rgb_keys;
    let color = |key: Vec4| Vec3::new(key.y, key.z, key.w);
    if t < keys[0].x {
        return color(keys[0]);
    }
    for pair in keys.windows(2) {
        let (s, e) = (pair[0], pair[1]);
        if t >= s.x && t <= e.x {
            let mix = |a: f32, b: f32| a * (e.x - t) / (e.x - s.x) + b * (t - s.x) / (e.x - s.x);
            return Vec3::new(mix(s.y, e.y), mix(s.z, e.z), mix(s.w, e.w));
        }
    }
    color(keys[keys.len() - 1])
}

/// `samplingWithoutAllocatingKeepsEveryBit`.
#[test]
fn a_gradient_is_what_it_always_was() {
    const EDGES: [f32; 8] = [f32::NAN, f32::NEG_INFINITY, -0.5, 0.0, 0.25, 0.5, 1.0, 1.5];
    let mut rng = Rng::from_seed(5);
    let mut undefined = 0;
    for round in 0..5000 {
        let mut gradient = GradientColor {
            alpha_keys: Vec::new(),
            rgb_keys: Vec::new(),
        };
        let mut time = rng.next_f32() * 0.3 - 0.1;
        for key in 0..=rng.next_usize_below(5) {
            gradient.alpha_keys.push(Vec2::new(time, rng.next_f32()));
            let (red, green, blue) = (rng.next_f32() * 2.0, rng.next_f32(), rng.next_f32());
            gradient.rgb_keys.push(Vec4::new(time, red, green, blue));
            // Two keys at one time divide by zero, which must stay the NaN it always was.
            if round % 9 != 0 || key != 0 {
                time += rng.next_f32() * 0.5;
            }
        }
        // The moment of a key as well. Java's test means to divide by zero, and with moments that are all
        // random it does not get there.
        let moments = EDGES.into_iter().chain([gradient.rgb_keys[0].x]);
        let mut moments = moments.collect::<Vec<_>>();
        moments.resize_with(30, || rng.next_f32() * 1.4 - 0.2);
        for t in moments {
            let expected = previous(&gradient, t);
            let bits = |color: Vec3| color.to_array().map(f32::to_bits);
            let own = gradient.get_rgb(t);
            if expected.is_nan() {
                undefined += 1;
                // Which of the NaNs it is, is the processor's.
                assert_eq!(expected.is_nan_mask(), own.is_nan_mask(), "at {t}");
            } else {
                assert_eq!(bits(own), bits(expected), "at {t}");
            }
            let of = |alpha| ColorUtils::color_f(alpha, expected.x, expected.y, expected.z);
            assert_eq!(gradient.get_color(t), of(gradient.get_alpha(t)), "at {t}");
            assert_eq!(gradient.get_rgb_color(t), of(1.0), "at {t}");
        }
    }
    assert!(undefined > 0, "no two keys were at one time");
}

/// Not in Java: `new GradientColor()` is white from one end to the other, both included.
#[test]
fn a_new_gradient_is_white_at_both_ends() {
    let gradient = GradientColor::default();
    for t in [-1.0, 0.0, 0.5, 1.0, 2.0] {
        assert_eq!(gradient.get_rgb(t), Vec3::ONE, "at {t}");
        assert_eq!(gradient.get_color(t), -1, "at {t}");
    }
}

/// Not in Java: `new GradientColor(new int[0])` has no keys, and is no reason to stop.
#[test]
fn a_gradient_of_no_colors_is_empty() {
    let gradient = GradientColor::from_colors(&[]);
    assert!(gradient.alpha_keys.is_empty() && gradient.rgb_keys.is_empty());
}
