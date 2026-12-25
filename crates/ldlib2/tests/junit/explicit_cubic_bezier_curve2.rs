//! `ExplicitCubicBezierCurve2Test` — a curve that has one height at each place, as an animation has one value at
//! each moment.
//!
//! `getYIsTheAllocatingSolveBitForBit` found that ours was not. Java divides by the width of the curve as
//! `double`, and it was done in `f32` here, so that a handle was off in the eighth digit and the height with it.
//! The header of `math::curve` promises that a file written by Java reads back the same, and a curve that is
//! sampled should be the same too. It is fixed.
//!
//! `pts.add(…)`, that the list of points can be added to, is what a `Vec` is.

use glam::Vec2;
use ldlib2::math::interpolations::cubic_bezier;
use ldlib2::math::{Curve, ExplicitCubicBezierCurve2};
use ldlib2::utils::Rng;

fn curve(points: [(f32, f32); 4]) -> ExplicitCubicBezierCurve2 {
    let [p0, c0, c1, p1] = points.map(Vec2::from);
    ExplicitCubicBezierCurve2::new(p0, c0, c1, p1)
}

#[track_caller]
fn close(own: f32, expected: f64, error: f32) {
    assert!((own - expected as f32).abs() <= error, "{own} {expected}");
}

/// `thirdPointHandlesMatchLegacyYOnlyCubic`.
#[test]
fn with_handles_at_the_thirds_only_the_height_is_a_cubic() {
    let third = 40.0 / 3.0;
    let curve = curve([
        (10.0, 0.2),
        (10.0 + third, 0.9),
        (10.0 + 2.0 * third, 0.1),
        (50.0, 0.8),
    ]);
    assert!(!curve.is_step());
    for step in 0..=20 {
        let t = step as f32 / 20.0;
        let point = curve.get_point(t);
        close(point.x, 10.0 + f64::from(t) * 40.0, 1e-4);
        close(point.y, cubic_bezier(t.into(), 0.2, 0.9, 0.1, 0.8), 1e-5);
    }
}

/// `horizontalHandlesAffectCurveShapeAccurately`.
#[test]
fn a_handle_that_is_further_along_makes_it_steeper() {
    let fast = curve([(0.0, 0.0), (0.05, 1.0), (0.2, 1.0), (1.0, 1.0)]);
    let slow = curve([(0.0, 0.0), (0.8, 0.0), (0.95, 0.0), (1.0, 1.0)]);
    assert!(fast.get_point(0.25).y > 0.8);
    assert!(slow.get_point(0.75).y < 0.2);

    // Wherever the cubic is at a parameter, the curve is at that place.
    let uneven = curve([(2.0, 0.1), (2.4, 0.95), (5.8, 0.05), (6.0, 0.9)]);
    for step in 1..20 {
        let u = f64::from(step) / 20.0;
        let x = cubic_bezier(u, 2.0, 2.4, 5.8, 6.0);
        let y = cubic_bezier(u, 0.1, 0.95, 0.05, 0.9);
        let point = uneven.get_point(((x - 2.0) / 4.0) as f32);
        close(point.x, x, 1e-4);
        close(point.y, y, 1e-4);
    }
}

/// `zeroWeightHandlesAreSmoothNotStep`.
#[test]
fn a_handle_on_its_end_is_no_step() {
    let curve = curve([(0.0, 0.0), (0.0, 0.0), (1.0, 1.0), (1.0, 1.0)]);
    assert!(!curve.is_step());
    close(curve.get_point(0.5).y, 0.5, 1e-4);
    let early = curve.get_point(0.25).y;
    assert!(early > 0.1 && early < 0.4, "{early}");
}

/// `stepMarkersHoldExpectedEndpointAndPlotCrispStep`.
#[test]
fn a_step_holds_one_end_and_is_three_points() {
    let left = curve([(0.0, 0.2), (0.0, 0.8), (0.8, 0.9), (1.0, 0.9)]);
    assert!(left.is_step());
    close(left.get_point(0.5).y, 0.2, 1e-5);
    let points = [(0.0, 0.2), (1.0, 0.2), (1.0, 0.9)].map(Vec2::from);
    assert_eq!(left.get_points(10), points);

    let right = curve([(0.0, 0.8), (0.0, 0.2), (0.8, 0.3), (1.0, 0.3)]);
    assert!(right.is_step());
    close(right.get_point(0.5).y, 0.3, 1e-5);
}

/// `handlesCrossedHandlesZeroWidthAndNonFiniteT`.
#[test]
fn crossed_handles_and_moments_that_are_none_do_no_harm() {
    let crossed = curve([(0.0, 0.0), (0.95, 0.1), (0.05, 0.9), (1.0, 1.0)]);
    for step in 1..10 {
        let u = f64::from(step) / 10.0;
        let x = cubic_bezier(u, 0.0, 0.95, 0.05, 1.0) as f32;
        let y = cubic_bezier(u, 0.0, 0.1, 0.9, 1.0);
        close(crossed.get_point(x).y, y, 1e-4);
    }
    assert_eq!(crossed.get_point(f32::NAN), Vec2::ZERO);
    assert_eq!(crossed.get_point(f32::NEG_INFINITY), Vec2::ZERO);
    assert_eq!(crossed.get_point(f32::INFINITY), Vec2::ONE);

    let spot = curve([(5.0, 2.0); 4]);
    assert_eq!(spot.get_point(0.5), Vec2::new(5.0, 2.0));
}

/// `previousY` — "getPoint(t).y as 2.2.48.3 computed it, before getY".
fn previous(curve: &ExplicitCubicBezierCurve2, t: f32) -> f32 {
    let ExplicitCubicBezierCurve2 { p0, c0, c1, p1 } = *curve;
    if c0.x == p0.x && c0.y != p0.y {
        return if c0.y > p0.y { p0.y } else { p1.y };
    }
    if c1.x == p1.x && c1.y != p1.y {
        return if c1.y > p1.y { p1.y } else { p0.y };
    }
    if t.is_nan() || t <= 0.0 {
        return p0.y;
    }
    let width = p1.x - p0.x;
    if t >= 1.0 || width <= 0.0 {
        return p1.y;
    }
    let along = |x: f32| (f64::from(x - p0.x) / f64::from(width)).clamp(0.0, 1.0);
    let (left, right, t) = (along(c0.x), along(c1.x), f64::from(t));
    let mut u = t;
    if (left - 1.0 / 3.0).abs() > 1e-6 || (right - 2.0 / 3.0).abs() > 1e-6 {
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..40 {
            let error = cubic_bezier(u, 0.0, left, right, 1.0) - t;
            // `4 * Math.ulp(t)` is less than this for any `t` up to one.
            if error.abs() <= 1e-7 {
                break;
            }
            if error < 0.0 {
                low = u;
            } else {
                high = u;
            }
            let inv = 1.0 - u;
            let slope =
                3.0 * (inv * inv * left + 2.0 * inv * u * (right - left) + u * u * (1.0 - right));
            let next = u - error / slope;
            let is_next = slope > 1e-12 && next > low && next < high;
            u = if is_next { next } else { 0.5 * (low + high) };
        }
    }
    let [y0, y1, y2, y3] = [p0.y, c0.y, c1.y, p1.y].map(f64::from);
    cubic_bezier(u, y0, y1, y2, y3) as f32
}

/// `getYIsTheAllocatingSolveBitForBit`.
#[test]
fn a_height_is_what_it_always_was() {
    const EDGES: [f32; 10] = [
        f32::NAN,
        f32::NEG_INFINITY,
        -1.0,
        0.0,
        f32::from_bits(1),
        1e-9,
        0.5,
        0.999_999_9,
        1.0,
        2.0,
    ];
    let mut rng = Rng::from_seed(11);
    for round in 0..20_000 {
        let mut random = || rng.next_f32();
        let x0 = random() * 4.0 - 2.0;
        let width = if round % 50 == 0 { 0.0 } else { random() * 3.0 };
        let mut anywhere = || x0 + width * random() * 1.2 - 0.1 * width;
        let (c0x, c1x) = match round % 7 {
            0 => (x0 + width / 3.0, x0 + 2.0 * width / 3.0),
            1 => (x0, anywhere()),
            2 => (anywhere(), x0 + width),
            _ => (anywhere(), anywhere()),
        };
        let (y0, y1) = (random(), random());
        let c0y = if round % 11 == 0 {
            y0
        } else {
            random() * 2.0 - 0.5
        };
        let c1y = if round % 13 == 0 {
            y1
        } else {
            random() * 2.0 - 0.5
        };
        let curve = curve([(x0, y0), (c0x, c0y), (c1x, c1y), (x0 + width, y1)]);
        for at in 0..40 {
            let t = EDGES.get(at).copied().unwrap_or_else(&mut random);
            let expected = previous(&curve, t).to_bits();
            assert_eq!(curve.get_y(t).to_bits(), expected, "{curve:?} at {t}");
            assert_eq!(curve.get_point(t).y.to_bits(), expected);
        }
    }
}
