//! `Transform2DValueTest` — the `transform` property.
//!
//! `resolveX` and `resolveY` are [`Length::resolve`], and they are asked through [`Transform2D::matrix`] as
//! well, for that is what an element is drawn with.
//!
//! Not repeated from `style::values`: `translateY`, an angle with a unit, and that `translate(10px, 50%)` keeps
//! both units.

use glam::{Vec2, Vec3};
use ldlib2::gui::ui::style::values::{Length, Transform2D};
use taffy::Point;

#[track_caller]
fn parse(text: &str) -> Transform2D {
    Transform2D::parse(text).unwrap_or_else(|| panic!("{text} is malformed"))
}

fn at(x: Length, y: Length) -> Point<Length> {
    Point { x, y }
}

/// Where the corner of an element of this size at the origin is drawn.
fn corner(transform: &Transform2D, size: Vec2) -> Vec2 {
    let matrix = transform.matrix(Vec2::ZERO, size);
    matrix.transform_point3(Vec3::ZERO).truncate()
}

/// `testTranslate`, `testTranslateX`, `testTranslateXPercent`.
#[test]
fn a_move_along_one_axis_leaves_the_other() {
    let (ten, twenty) = (Length::Px(10.0), Length::Px(20.0));
    assert_eq!(parse("translate(10, 20)").translate, at(ten, twenty));
    let fifteen = Length::Px(15.0);
    assert_eq!(parse("translateX(15)").translate, at(fifteen, Length::ZERO));
    let half = Length::Percent(50.0);
    assert_eq!(parse("translateX(50%)").translate, at(half, Length::ZERO));
    assert_eq!(parse("translate(50%, 20px)").translate, at(half, twenty));
}

/// `testTranslateFullPercent` and `testTranslatePxResolve`.
#[test]
fn a_percentage_is_of_the_element_and_a_pixel_is_a_pixel() {
    let whole = parse("translate(100%, 100%)");
    assert_eq!(whole.translate.x.resolve(200.0), Some(200.0));
    assert_eq!(whole.translate.y.resolve(100.0), Some(100.0));
    let size = Vec2::new(200.0, 100.0);
    assert!(corner(&whole, size).abs_diff_eq(size, 1e-3));

    let fixed = parse("translate(10, 20)");
    assert_eq!(fixed.translate.x.resolve(500.0), Some(10.0));
    assert_eq!(fixed.translate.y.resolve(500.0), Some(20.0));
    let moved = corner(&fixed, Vec2::splat(500.0));
    assert!(moved.abs_diff_eq(Vec2::new(10.0, 20.0), 1e-3));
}

/// `testScale`, `testRotation`, `testPivot`. A pivot is a fraction, so `50` is far outside, in Java too.
#[test]
fn each_function_sets_its_own() {
    assert_eq!(parse("scale(2)").scale, Vec2::splat(2.0));
    assert_eq!(parse("scale(2, 3)").scale, Vec2::new(2.0, 3.0));
    assert_eq!(parse("rotate(45)").rotation, 45.0);
    assert_eq!(parse("rotate(90deg)").rotation, 90.0);
    assert_eq!(parse("pivot(50, 50)").pivot, Vec2::splat(50.0));
}

/// `testMultipleTransforms` and `testEmptyTransform`.
#[test]
fn several_functions_are_one_transform_and_none_changes_nothing() {
    let expected = Transform2D {
        translate: at(Length::Px(10.0), Length::Px(20.0)),
        scale: Vec2::splat(2.0),
        rotation: 45.0,
        pivot: Vec2::splat(0.5),
    };
    assert_eq!(parse("translate(10, 20) rotate(45) scale(2)"), expected);
    assert_eq!(parse(""), Transform2D::IDENTITY);
    assert_eq!(Transform2D::IDENTITY.pivot, Vec2::splat(0.5));
}
