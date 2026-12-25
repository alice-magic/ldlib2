//! `DistanceTransformTest` — the picture of a glyph as distances to its edge.
//!
//! # How far this goes without a font
//!
//! All the way. The shapes are a rectangle, a disc and a straight edge, and how far each pixel of those is from the
//! edge is known: what is asserted is a distance, and not a picture somebody once found good. Where it stops is
//! what comes before and after: that a rasteriser gives such pictures, and what a shader makes of the field.
//!
//! `upscale` and that a picture has as many bytes as pixels are in `client::font::field`, with that hard edges are
//! the same either way.

use ldlib2::client::font::field::{Bitmap, ON_EDGE};

/// The distance a pixel of a field stands for.
fn distance(field: &Bitmap, x: usize, y: usize, spread: f32) -> f32 {
    let edge = f32::from(ON_EDGE);
    (f32::from(field.get(x, y)) - edge) * spread / edge
}

fn solid(width: usize, height: usize) -> Bitmap {
    Bitmap::from_fn(width, height, |_, _| 255)
}

/// From the middle of a picture with that many pixels on a side.
fn from_middle(size: usize, x: f32, y: f32) -> f32 {
    let middle = (size - 1) as f32 / 2.0;
    (x - middle).hypot(y - middle)
}

/// `antiAliasedDisc` — by looking at 64 places in each pixel, "which is what FreeType hands back for an outline".
fn disc(size: usize, radius: f32) -> Bitmap {
    let part = |step: usize| (step as f32 + 0.5) / 8.0 - 0.5;
    Bitmap::from_fn(size, size, |x, y| {
        let covered = (0..64).filter(|step| {
            let (x, y) = (x as f32 + part(step % 8), y as f32 + part(step / 8));
            from_middle(size, x, y) <= radius
        });
        (255.0 * covered.count() as f32 / 64.0).round() as u8
    })
}

/// `producesThePaddedSize`, `isPositiveInsideAndNegativeOutside`, `blankMaskIsEntirelyOutside`.
#[test]
fn inside_is_more_than_the_edge_and_outside_less() {
    let field = solid(4, 5).field_of_mask(3, 3.0);
    assert_eq!((field.width(), field.height()), (10, 11));
    let field = solid(10, 10).field_of_mask(4, 4.0);
    assert!(field.get(9, 9) > ON_EDGE && field.get(0, 0) < ON_EDGE);
    let blank = Bitmap::from_fn(8, 8, |_, _| 0).field_of_mask(2, 2.0);
    assert!(blank.data().iter().all(|pixel| *pixel < ON_EDGE));
}

/// `distancesMatchTheAnalyticSolutionForARectangle`.
#[test]
fn distances_from_a_rectangle_are_right() {
    let field = solid(16, 16).field_of_mask(6, 6.0);
    for step in 1..=4 {
        let (out, inside) = (6 - step, 6 + step - 1);
        let expected = step as f32;
        assert!((distance(&field, out, 14, 6.0) + expected).abs() <= 1.0);
        assert!((distance(&field, inside, 14, 6.0) - expected).abs() <= 1.0);
    }
}

/// `distancesMatchTheAnalyticSolutionForADisc`.
#[test]
fn distances_from_a_disc_are_right() {
    const SIZE: usize = 40;
    let is_in = |x: usize, y: usize| from_middle(SIZE, x as f32, y as f32) <= 15.0;
    let mask = Bitmap::from_fn(SIZE, SIZE, |x, y| if is_in(x, y) { 255 } else { 0 });
    let field = mask.field_of_mask(8, 8.0);
    let mut asked = 0;
    for x in 0..SIZE {
        // Past seven the field has no more to say.
        let expected = 15.0 - (x as f32 - 19.5).abs();
        if expected.abs() <= 7.0 {
            let own = distance(&field, x + 8, 8 + 20, 8.0);
            assert!((own - expected).abs() <= 1.5, "{x}: {own} {expected}");
            asked += 1;
        }
    }
    assert!(asked > 20);
}

/// `subPixelTransformIsFarMoreAccurateThanThresholding` — "the whole reason `fromCoverage` exists".
#[test]
fn coverage_is_far_better_than_a_mask_near_the_edge() {
    const SIZE: usize = 48;
    let disc = disc(SIZE, 18.0);
    let worst = |field: &Bitmap| {
        let pixels = (0..SIZE * SIZE).map(|at| (at % SIZE, at / SIZE));
        let errors = pixels.filter_map(|(x, y)| {
            let expected = 18.0 - from_middle(SIZE, x as f32, y as f32);
            // The shader looks no further than that.
            let is_near = expected.abs() <= 2.0;
            is_near.then(|| (distance(field, x + 8, y + 8, 8.0) - expected).abs())
        });
        errors.fold(0.0, f32::max)
    };
    let mask = worst(&disc.field_of_mask(8, 8.0));
    let coverage = worst(&disc.field_of_coverage(8, 8.0));
    // In Java 0.93 and 0.52. What is left is where a whole pixel is next to none, all around a curve.
    assert!(coverage < mask * 0.6, "{coverage} and {mask}");
}

/// `subPixelTransformTracksAStraightEdge`, at 9.35. A whole pixel next to an empty one counts as half a pixel from
/// the edge, which here costs 0.17 all along the inside. Java's test calls that a known residual.
#[test]
fn a_straight_edge_is_where_it_is() {
    const EDGE: f32 = 9.35;
    let covered = |x: usize| (x as f32 + 0.5 - EDGE).clamp(0.0, 1.0);
    let upright = Bitmap::from_fn(24, 24, |x, _| (255.0 * covered(x)).round() as u8);
    let field = upright.field_of_coverage(6, 6.0);
    for x in 7..12 {
        let expected = x as f32 - EDGE;
        let own = distance(&field, x + 6, 18, 6.0);
        assert!((own - expected).abs() <= 0.2, "{x}: {own} {expected}");
    }
}

/// `subPixelTransformKeepsTheSignCorrect` and `treatsAntiAliasedCoverageAsHalfWayOnTheEdge`.
#[test]
fn a_pixel_is_inside_when_more_than_half_of_it_is() {
    let field = disc(32, 12.0).field_of_coverage(6, 6.0);
    assert!(field.get(6 + 15, 6 + 15) > ON_EDGE && field.get(0, 0) < ON_EDGE);

    // A stem with a ramp at its left, like one that was drawn.
    let stem = Bitmap::from_fn(12, 12, |x, _| match x {
        0..=2 => 0,
        3 => 60,
        4 => 200,
        _ => 255,
    });
    let field = stem.field_of_mask(4, 4.0);
    assert!(field.get(4 + 3, 10) < ON_EDGE && field.get(4 + 4, 10) > ON_EDGE);
}
