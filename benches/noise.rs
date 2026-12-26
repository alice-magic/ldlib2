//! `math::noise` — what a sample costs, and what a seed does to one.

mod harness;

use std::hint::black_box;

use ldlib2::math::noise::PerlinNoise;

const POINTS: usize = 1024;

/// None is on a whole coordinate. There Perlin noise is zero whatever the seed, and compares equal to anything.
fn points() -> Vec<[f64; 3]> {
    let at = |i: usize| i as f64;
    (0..POINTS).map(|i| [at(i) * 0.37 + 0.11, at(i) * 0.73 + 0.23, at(i) * 1.19 + 0.41]).collect()
}

/// The mean distance between two fields over the points.
fn distance(points: &[[f64; 3]], a: impl Fn(&[f64; 3]) -> f64, b: impl Fn(&[f64; 3]) -> f64) -> f64 {
    points.iter().map(|point| (a(point) - b(point)).abs()).sum::<f64>() / points.len() as f64
}

fn main() {
    let points = points();
    let noise = PerlinNoise::with_seed(3.5);
    let sum = |sample: &dyn Fn(&[f64; 3]) -> f64| black_box(&points).iter().map(sample).sum::<f64>();

    harness::header("math::noise, per sample");
    harness::case("One octave of noise is sampled", POINTS, || {
        sum(&|&[x, y, z]| noise.smooth_noise(x, y, z))
    });
    harness::case("Six octaves are sampled on one axis", POINTS, || sum(&|&[x, _, _]| noise.noise1(x)));
    harness::case("Six octaves are sampled on two axes", POINTS, || sum(&|&[x, y, _]| noise.noise2(x, y)));
    harness::case("Six octaves are sampled on three axes", POINTS, || {
        sum(&|&[x, y, z]| noise.noise3(x, y, z))
    });

    let (seeded, zero) = (PerlinNoise::with_seed(4.0), PerlinNoise::with_seed(0.0));
    let own = |&[x, y, z]: &[f64; 3]| seeded.smooth_noise(x, y, z);
    let unmoved = distance(&points, own, |&[x, y, z]| zero.smooth_noise(x, y, z));
    let moved = distance(&points, own, |&[x, y, z]| zero.smooth_noise(x + 4.0, y + 4.0, z + 4.0));
    println!("\nMean distance of one octave with seed 4 to one with seed 0, over {POINTS} points:");
    println!("{unmoved:.4} at the same point, {moved:.1e} at the point moved by 4.");
}
