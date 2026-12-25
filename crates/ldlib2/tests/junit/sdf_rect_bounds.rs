//! `SdfRectBoundsTest` — the pixels a rounded box can change, against a copy of `sdf_rect_batched.fsh` that runs
//! here: every pixel the shader gives a colour has to lie inside.
//!
//! This is as far as a test goes for something that is drawn. The copy is Java's own, line by line, and whether
//! it is what a device does is Java's claim and not checked here either.
//!
//! [`sdf_bounds`] is given the pose of a box, where Java's has the corners of its quad and works out the pose.
//! So `rejectsQuadsThatAreNotParallelograms` cannot be asked, for no pose makes one, and
//! `rejectsDegenerateQuads` is a pose that flattens, which `rendering::batch` tests.

use glam::{Mat4, Vec2, Vec4};
use ldlib2::gui::ui::rendering::batch::{SDF_MARGIN, sdf_bounds};
use ldlib2::utils::Rng;

/// `SdfRectBounds.SLACK`, which is private in both.
const SLACK: f32 = 0.5;

/// `Affine` — from the box to the window: `center + x * across + y * down`.
#[derive(Clone, Copy, Debug)]
struct Affine {
    center: Vec2,
    across: Vec2,
    down: Vec2,
}

impl Affine {
    fn pose(&self) -> Mat4 {
        let column = |axis: Vec2| axis.extend(0.0).extend(0.0);
        let center = self.center.extend(0.0).extend(1.0);
        Mat4::from_cols(column(self.across), column(self.down), Vec4::Z, center)
    }

    fn to_window(self, local: Vec2) -> Vec2 {
        self.center + self.across * local.x + self.down * local.y
    }

    fn to_local(self, window: Vec2) -> Vec2 {
        let from = window - self.center;
        let area = self.across.perp_dot(self.down);
        Vec2::new(from.perp_dot(self.down), self.across.perp_dot(from)) / area
    }
}

#[derive(Clone, Copy, Debug)]
struct Shape {
    half: Vec2,
    radius: f32,
    border: f32,
}

impl Shape {
    /// `sdRRect` with all four radii the same, the only case the bounds are for.
    fn rounded(point: Vec2, half: Vec2, radius: f32) -> f32 {
        let from = point.abs() - (half - radius);
        from.max_element().min(0.0) + from.max(Vec2::ZERO).length() - radius
    }

    /// To the outer edge of the border, and to the inner one.
    fn distances(&self, point: Vec2) -> [f32; 2] {
        let inner = (self.half - self.border).max(Vec2::ZERO);
        [
            Self::rounded(point, self.half, self.radius),
            Self::rounded(point, inner, (self.radius - self.border).max(0.0)),
        ]
    }
}

fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Whether the shader writes anything at a pixel, with the derivatives over the four it is worked out with.
fn touches(at: Affine, shape: Shape, x: i32, y: i32) -> bool {
    let (left, up) = (x & !1, y & !1);
    let distances = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(right, down)| {
        let pixel = Vec2::new((left + right) as f32, (up + down) as f32);
        shape.distances(at.to_local(pixel + 0.5))
    });
    let (column, row) = ((x - left) as usize, 2 * (y - up) as usize);
    let coverage = [0, 1].map(|edge| {
        let across = distances[row + 1][edge] - distances[row][edge];
        let down = distances[2 + column][edge] - distances[column][edge];
        let blur = (across.abs() + down.abs()).max(1e-3);
        1.0 - smoothstep(-0.5 * blur, 0.5 * blur, distances[row + column][edge])
    });
    let [outer, fill] = coverage;
    fill > 0.0 || outer - fill > 0.0
}

/// Checks every pixel of the quad, and gives how many of its margin the bounds leave out.
#[track_caller]
fn check(at: Affine, shape: Shape) -> usize {
    let bounds = sdf_bounds(&at.pose(), Vec2::ZERO, shape.half, 1.0);
    let (min, max) = bounds.expect("the box is not flat");
    // What is drawn has to be inside without the slack, which is there for a device.
    let tolerance = SLACK - 1e-3;
    let (inner_min, inner_max) = (min + tolerance, max - tolerance);

    let quad = shape.half + SDF_MARGIN;
    let corners = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
        .map(|corner| at.to_window(quad * Vec2::from(corner)));
    let from = corners.into_iter().reduce(Vec2::min).unwrap().floor() - 1.0;
    let to = corners.into_iter().reduce(Vec2::max).unwrap().ceil();
    let (min, max) = (min.floor(), max.ceil());
    let mut left_out = 0;
    for y in from.y as i32..=to.y as i32 {
        for x in from.x as i32..=to.x as i32 {
            let pixel = Vec2::new(x as f32, y as f32);
            let center = pixel + 0.5;
            if !at.to_local(center).abs().cmple(quad).all() {
                continue;
            }
            if touches(at, shape, x, y) {
                let is_in = center.cmpge(inner_min).all() && center.cmple(inner_max).all();
                assert!(is_in, "{center} is drawn by {at:?} {shape:?}");
            } else if pixel.cmplt(min).any() || pixel.cmpge(max).any() {
                left_out += 1;
            }
        }
    }
    left_out
}

/// `axisAlignedAtHighGuiScaleDropsMostOfTheMargin`.
#[test]
fn at_a_high_gui_scale_most_of_the_margin_is_left_out() {
    // Four pixels to a unit, and the margin of the quad is a unit.
    let at = Affine {
        center: Vec2::new(200.25, 120.75),
        across: Vec2::new(4.0, 0.0),
        down: Vec2::new(0.0, -4.0),
    };
    let shape = Shape {
        half: Vec2::new(30.0, 8.0),
        radius: 3.0,
        border: 1.0,
    };
    assert!(check(at, shape) > 0);
    // The blur reaches a pixel out, and then there is the slack: well short of four.
    let (min, max) = sdf_bounds(&at.pose(), Vec2::ZERO, shape.half, 1.0).unwrap();
    assert!(min.x >= 200.25 - 120.0 - 1.51 && max.x <= 200.25 + 120.0 + 1.51);
}

/// `randomTransformsNeverLoseADrawnPixel`, its eight seeds in one.
#[test]
fn no_pixel_is_lost_however_the_box_is_turned() {
    let mut rng = Rng::from_seed(1);
    for _ in 0..480 {
        let mut one_in = |count: usize| rng.next_usize_below(count) == 0;
        let [is_uneven, is_straight, is_skewed] = [one_in(3), one_in(3), one_in(4)];
        let [is_flipped, is_line, is_column] = [one_in(2), one_in(8), one_in(8)];
        let [is_sharp, is_plain] = [one_in(4), one_in(3)];
        let mut random = |most: f32| rng.next_f32() * most;
        let scale = 0.5 + random(5.5);
        let aspect = if is_uneven { 0.4 + random(2.0) } else { 1.0 };
        let angle = if is_straight {
            0.0
        } else {
            random(std::f32::consts::TAU)
        };
        let skew = if is_skewed { random(1.0) - 0.5 } else { 0.0 };
        let across = Vec2::from_angle(angle);
        let down = (across.perp() + skew * across) * scale * aspect;
        let at = Affine {
            center: Vec2::new(100.0 + random(10.0), 100.0 + random(10.0)),
            across: across * scale,
            down: if is_flipped { -down } else { down },
        };
        let shape = Shape {
            half: Vec2::new(
                if is_line { 0.0 } else { random(14.0) },
                if is_column { 0.0 } else { random(14.0) },
            ),
            radius: if is_sharp { 0.0 } else { random(12.0) },
            border: if is_plain { 0.0 } else { random(5.0) },
        };
        check(at, shape);
    }
}
