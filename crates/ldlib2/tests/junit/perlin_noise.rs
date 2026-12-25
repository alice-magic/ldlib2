//! `PerlinNoiseTest` — that a seed moves all three axes alike.
//!
//! `math::noise` has a test that claims the same, `a_seed_slides_the_field_rather_than_reshuffling_it`. It
//! compares whole numbers, and there the noise is zero whatever the seed is. This is Java's, with fractions.

use ldlib2::math::PerlinNoise;

/// `smoothNoiseAppliesSeedEquallyToAllThreeAxes`.
#[test]
fn a_seed_moves_every_axis_by_as_much() {
    let seed = 17.35;
    let (seeded, zero) = (PerlinNoise::with_seed(seed), PerlinNoise::with_seed(0.0));
    let (x, y, z) = (1.25, -2.4, 3.7);
    let moved = zero.smooth_noise(x + seed, y + seed, z + seed);
    assert!((moved - seeded.smooth_noise(x, y, z)).abs() < 1e-12);
    // Which says something only where there is any.
    assert!(moved.abs() > 1e-3);
    assert_ne!(moved, zero.smooth_noise(x, y, z));
}
