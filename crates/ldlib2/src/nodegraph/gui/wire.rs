//! `gui/wire/`, and the half of `WireElement` that is geometry — the line a wire is drawn along.
//!
//! Points in, points out, as in Java, where the router says of itself that it depends on nothing. What
//! became of the rest of `WireElement`'s 38 KB:
//!
//! - **The maths is here**, all of it: [`route`] for the styles that route, [`WirePath::new`] for the
//!   stubs and the way through reroute points, [`round_corners`], and the tests for whether a point or a
//!   box is on the line.
//! - **Noticing that it is out of date is gone.** Fifteen fields hold what the points were last built
//!   from, `builtParentOffset`, `lastLod`, `lastStyle`, `lastUsedFromPort` and so on, and four methods
//!   compare them, each with a comment about the wire that was once left hanging in the air. A
//!   [`WirePath`] is worked out from the graph whenever somebody asks, and cannot be out of date. That is
//!   four points for most wires, and those outside of the view are skipped before it.
//! - **Finding its ports** is [`Scene::wire_path`](super::scene::Scene::wire_path).
//! - **Drawing it** is [`draw`](super::draw).
//!
//! `WireRouter.Axis` is made from the `PortOrientation` and has the same two values, so it is
//! [`PortOrientation`].
//!
//! # Curves
//!
//! A curved wire is a cubic Bézier, cut into lines where it bends: each piece is halved until both of its
//! control points are within 0.4 units of the line between its ends, and a cubic never strays further
//! than they do. It is points and not a curve because the pointer has to hit what is seen.

use glam::{Vec2, Vec2Swizzles};
use serde::{Deserialize, Serialize};

use super::area::Area;
use crate::nodegraph::port::PortOrientation;

/// `DEFAULT_MIN_JOG` — how far a wire goes straight out of a port before it may turn back.
pub const DEFAULT_MIN_JOG: f32 = 24.0;
/// `BACKWARD_DETOUR` — how far a wire that goes straight back bows out. It would run over both nodes.
pub const BACKWARD_DETOUR: f32 = 48.0;
/// How thick a wire is to the pointer.
const HIT_WIDTH: f32 = 2.0;

const EPSILON: f32 = 1e-3;
/// `FORWARD_TANGENT` — how much of the way between two ports the control points reach. Half puts them
/// above each other in the middle, which makes the S that every node editor draws.
const FORWARD_TANGENT: f32 = 0.5;
/// `BACKWARD_TANGENT` — the same for a wire that goes back, times the square root of how far. In
/// proportion, one across the canvas would be a loop as large as the canvas.
const BACKWARD_TANGENT: f32 = 6.25;
/// `FLATNESS` — how far the lines may stray from the curve.
const FLATNESS: f32 = 0.4;
/// `MAX_DEPTH` — how often a curve is halved at most, so it is 64 lines at most.
const MAX_DEPTH: u32 = 6;

/// `WireRouteStyle` — how a wire gets from one port to the other. The whole view has one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WireRouteStyle {
    /// `DEFAULT` — straight, with a short stub at each port.
    #[default]
    Default,
    /// `CURVED`.
    Curved,
    /// `OCTILINEAR` — along the axes, and at 45° between them.
    Octilinear,
    /// `ORTHOGONAL` — along the axes only.
    Orthogonal,
    /// `STRAIGHT` — from port to port.
    Straight,
}

impl WireRouteStyle {
    /// `values()`, for a menu.
    pub const ALL: [Self; 5] = [
        Self::Default,
        Self::Curved,
        Self::Octilinear,
        Self::Orthogonal,
        Self::Straight,
    ];

    /// `getTranslationKey`.
    pub const fn translation_key(self) -> &'static str {
        match self {
            Self::Default => "graph.wire_style.default",
            Self::Curved => "graph.wire_style.curved",
            Self::Octilinear => "graph.wire_style.octilinear",
            Self::Orthogonal => "graph.wire_style.orthogonal",
            Self::Straight => "graph.wire_style.straight",
        }
    }

    /// `getCornerRadius` and `getCornerSegments` — how its corners are rounded. `None` for the curve,
    /// which has none. The octilinear one is rounded a little: the wire is drawn as a wide strip, and a
    /// hard corner is a notch in it.
    pub const fn fillet(self) -> Option<(f32, usize)> {
        match self {
            Self::Default | Self::Straight => Some((6.0, 8)),
            Self::Octilinear => Some((3.0, 3)),
            Self::Orthogonal => Some((8.0, 8)),
            Self::Curved => None,
        }
    }

    /// `isRouted` — whether [`route`] has a say in it.
    pub const fn is_routed(self) -> bool {
        matches!(self, Self::Curved | Self::Octilinear | Self::Orthogonal)
    }
}

// ---- routing ----

/// `WireRouter.route` — the points from `from` to `to`, both included. `min_jog` is the least a wire
/// that turns back goes straight out of each.
pub fn route(
    (from, from_axis): (Vec2, PortOrientation),
    (to, to_axis): (Vec2, PortOrientation),
    style: WireRouteStyle,
    min_jog: f32,
) -> Vec<Vec2> {
    if style == WireRouteStyle::Curved {
        return curve(from, from_axis, to, to_axis, min_jog);
    }
    let path = orthogonal_path(from, from_axis, to, to_axis, min_jog);
    match style {
        WireRouteStyle::Octilinear => chamfer_corners(&path, f32::INFINITY),
        _ => path,
    }
}

/// `curve`.
fn curve(
    from: Vec2,
    from_axis: PortOrientation,
    to: Vec2,
    to_axis: PortOrientation,
    min_tangent: f32,
) -> Vec<Vec2> {
    // Both are measured from the source to the target. The other way round, the arriving end would take
    // every wire for one that goes back.
    let tangent = |axis: PortOrientation| {
        let way = direction(axis);
        let ahead = (to - from).dot(way);
        let reach = if ahead >= 0.0 {
            FORWARD_TANGENT * ahead
        } else {
            BACKWARD_TANGENT * (-ahead).sqrt()
        };
        way * reach.max(min_tangent)
    };
    let mut points = vec![from];
    let controls = [from, from + tangent(from_axis), to - tangent(to_axis), to];
    subdivide(controls, 0, &mut points);
    simplify(points)
}

/// Which way a wire leaves a port, and the way it arrives.
fn direction(axis: PortOrientation) -> Vec2 {
    match axis {
        PortOrientation::Horizontal => Vec2::X,
        PortOrientation::Vertical => Vec2::Y,
    }
}

/// `subdivide` — adds what comes after the first point of the cubic, by de Casteljau's halving.
fn subdivide([start, a, b, end]: [Vec2; 4], depth: u32, points: &mut Vec<Vec2>) {
    let strays = |control| distance_to_chord(start, end, control) > FLATNESS;
    if depth >= MAX_DEPTH || !(strays(a) || strays(b)) {
        points.push(end);
        return;
    }
    let (first, middle, last) = (start.midpoint(a), a.midpoint(b), b.midpoint(end));
    let (left, right) = (first.midpoint(middle), middle.midpoint(last));
    let center = left.midpoint(right);
    subdivide([start, first, left, center], depth + 1, points);
    subdivide([center, right, last, end], depth + 1, points);
}

/// `distanceToChord` — from `point` to the line through `a` and `b`. Where the two are one, a loop back
/// to where it began, every point would be on that line, so it is the distance to them.
fn distance_to_chord(a: Vec2, b: Vec2, point: Vec2) -> f32 {
    let length = a.distance(b);
    if length < EPSILON {
        return point.distance(a);
    }
    (b - a).perp_dot(point - a).abs() / length
}

/// `orthogonalPath` — out along one axis, across halfway between the two, and in along the other.
fn orthogonal_path(
    from: Vec2,
    from_axis: PortOrientation,
    to: Vec2,
    to_axis: PortOrientation,
    min_jog: f32,
) -> Vec<Vec2> {
    use PortOrientation::{Horizontal, Vertical};
    let between = match (from_axis, to_axis) {
        (Horizontal, Horizontal) => lanes(from, to, min_jog).to_vec(),
        // The same, with x for y.
        (Vertical, Vertical) => {
            let lanes = lanes(from.yx(), to.yx(), min_jog);
            lanes.map(|point| point.yx()).to_vec()
        }
        // A single elbow.
        (Horizontal, Vertical) => vec![Vec2::new(to.x, from.y)],
        (Vertical, Horizontal) => vec![Vec2::new(from.x, to.y)],
    };
    let ends = |point| std::iter::once(point);
    simplify(ends(from).chain(between).chain(ends(to)))
}

/// The corners between two ports on the sides of their nodes. For one ahead there are two, given twice.
fn lanes(from: Vec2, to: Vec2, min_jog: f32) -> [Vec2; 4] {
    if to.x > from.x {
        let trunk = from.x.midpoint(to.x);
        let (out, back) = (Vec2::new(trunk, from.y), Vec2::new(trunk, to.y));
        return [out, out, back, back];
    }
    // Out far enough to clear the node, back on a lane between the two, and in from before the target.
    let is_level = (to.y - from.y).abs() < EPSILON;
    let lane = if is_level {
        from.y + BACKWARD_DETOUR
    } else {
        from.y.midpoint(to.y)
    };
    let (out, back) = (from.x + min_jog, to.x - min_jog);
    [
        Vec2::new(out, from.y),
        Vec2::new(out, lane),
        Vec2::new(back, lane),
        Vec2::new(back, to.y),
    ]
}

/// `chamferCorners` — cuts every corner off, by as much along both of its sides and by no more than
/// `most`. Between lines along the axes that is a diagonal of 45°.
///
/// A line between two corners is shared, and each may take half of it. Those at the ends are not.
/// Without a limit that alone makes the octilinear style: a wire flatter than 45° goes straight, across,
/// and straight again, and a steeper one across, straight, and across.
fn chamfer_corners(points: &[Vec2], most: f32) -> Vec<Vec2> {
    let last = points.len().saturating_sub(1);
    let mut cut = Vec::with_capacity(points.len() * 2);
    for (at, corner) in points.iter().copied().enumerate() {
        if at == 0 || at == last {
            cut.push(corner);
            continue;
        }
        let (before, after) = (points[at - 1], points[at + 1]);
        let share =
            |other: Vec2, is_end: bool| corner.distance(other) * if is_end { 1.0 } else { 0.5 };
        let length = share(before, at == 1).min(share(after, at + 1 == last));
        let towards =
            |other: Vec2| corner + (other - corner).normalize_or_zero() * length.min(most);
        cut.extend([towards(before), towards(after)]);
    }
    simplify(cut)
}

/// `simplify` — drops points that change nothing: one on top of the one before it, and one in the middle
/// of a straight line. A turn by 180° stays.
fn simplify(points: impl IntoIterator<Item = Vec2>) -> Vec<Vec2> {
    let mut kept: Vec<Vec2> = Vec::new();
    for point in points {
        if kept
            .last()
            .is_some_and(|last| last.distance(point) < EPSILON)
        {
            continue;
        }
        while let [.., before, last] = kept[..]
            && is_straight_through(before, last, point)
        {
            kept.pop();
        }
        kept.push(point);
    }
    kept
}

/// `isStraightThrough` — whether `b` is on the way from `a` to `c`, and no corner.
fn is_straight_through(a: Vec2, b: Vec2, c: Vec2) -> bool {
    let (inward, outward) = (b - a, c - b);
    if inward.length() < EPSILON || outward.length() < EPSILON {
        return true;
    }
    let (inward, outward) = (inward.normalize(), outward.normalize());
    inward.perp_dot(outward).abs() < 1e-4 && inward.dot(outward) > 0.0
}

// ---- one wire ----

/// One end of a wire.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WireEnd {
    /// Where it is on the canvas.
    pub position: Vec2,
    /// Which way it leaves. Sideways for an end that is held by the pointer.
    pub axis: PortOrientation,
    /// `getPortWireOffset` — how long the stub is that it leaves by.
    pub stub: f32,
}

impl WireEnd {
    /// The stub of a port, and of an end without one.
    pub const STUB: f32 = 15.0;
    /// The stub of a port on a block, which is further in.
    pub const BLOCK_STUB: f32 = 20.0;

    /// An end that is at no port.
    pub fn loose(position: Vec2) -> Self {
        Self {
            position,
            axis: PortOrientation::Horizontal,
            stub: Self::STUB,
        }
    }
}

/// `rawPoints` — the line a wire takes over the canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct WirePath {
    points: Vec<Vec2>,
    style: WireRouteStyle,
}

impl WirePath {
    /// `buildRoutePoints`. `dots` are the two dots of each reroute point on the way, where the wire
    /// arrives and where it leaves.
    ///
    /// Between its own two dots a point is always crossed straight. What is between two points is routed,
    /// so a wire that goes through some still looks as its style says.
    pub fn new(style: WireRouteStyle, from: WireEnd, to: WireEnd, dots: &[[Vec2; 2]]) -> Self {
        let anchors = dots.iter().flatten().copied();
        let start = from.position + direction(from.axis) * from.stub;
        let end = to.position - direction(to.axis) * to.stub;
        let mut points = vec![from.position];
        if style == WireRouteStyle::Straight {
            points.extend(anchors);
        } else if !style.is_routed() {
            points.push(start);
            points.extend(anchors);
            points.push(end);
        } else {
            let min_jog = DEFAULT_MIN_JOG.max(from.stub).max(to.stub);
            let mut leaves = (start, from.axis);
            points.push(start);
            for [arrival, departure] in dots {
                let arrives = (*arrival, PortOrientation::Horizontal);
                points.extend(route(leaves, arrives, style, min_jog).into_iter().skip(1));
                points.push(*departure);
                leaves = (*departure, PortOrientation::Horizontal);
            }
            let last = route(leaves, (end, to.axis), style, min_jog);
            points.extend(last.into_iter().skip(1));
        }
        points.push(to.position);
        Self { points, style }
    }

    /// `getRoutePoints` — what the pointer hits. There are at least two.
    pub fn points(&self) -> &[Vec2] {
        &self.points
    }

    /// `drawPoints` — with the corners rounded, unless it is drawn `simplified` and a corner is smaller
    /// than a pixel.
    pub fn drawn(&self, simplified: bool) -> Vec<Vec2> {
        match self.style.fillet() {
            Some((radius, segments)) if !simplified => {
                round_corners(&self.points, radius, segments)
            }
            _ => self.points.clone(),
        }
    }

    /// The box around it, with room for how thick it is.
    pub fn bounds(&self) -> Area {
        let around = Area::around(self.points.iter().copied());
        around.unwrap_or_default().grown(HIT_WIDTH)
    }

    fn segments(&self) -> impl Iterator<Item = (Vec2, Vec2)> {
        self.points.windows(2).map(|ends| (ends[0], ends[1]))
    }

    /// `isIntersectWithPoint`.
    pub fn is_hit(&self, point: Vec2) -> bool {
        let reach = HIT_WIDTH / 2.0;
        self.segments()
            .any(|(a, b)| distance_to_segment(point, a, b) <= reach)
    }

    /// `isOverlapping` — whether any of it is in `area`.
    pub fn overlaps(&self, area: Area) -> bool {
        let area = area.grown(HIT_WIDTH / 2.0);
        self.segments().any(|(a, b)| crosses(area, a, b))
    }
}

/// `distanceToSegment`, and `isMouseOverLine`.
fn distance_to_segment(point: Vec2, a: Vec2, b: Vec2) -> f32 {
    let along = b - a;
    let length = along.length_squared();
    let part = if length < 1e-6 {
        0.0
    } else {
        ((point - a).dot(along) / length).clamp(0.0, 1.0)
    };
    point.distance(a + along * part)
}

/// `segmentIntersectsAabb` — clips the line from `a` to `b` by the two pairs of edges, and sees whether
/// anything is left. That is so for an end inside of it, too.
fn crosses(area: Area, a: Vec2, b: Vec2) -> bool {
    let (mut first, mut last) = (0.0_f32, 1.0_f32);
    for axis in [0, 1] {
        let along = b[axis] - a[axis];
        let (min, max) = (area.min[axis], area.max[axis]);
        if along.abs() < 1e-8 {
            if a[axis] < min || a[axis] > max {
                return false;
            }
            continue;
        }
        let (enters, leaves) = ((min - a[axis]) / along, (max - a[axis]) / along);
        first = first.max(enters.min(leaves));
        last = last.min(enters.max(leaves));
    }
    first <= last
}

/// `reroutePointInsertIndex` — which piece of `way` a point dropped at `position` should bend, for
/// [`GraphModel::insert_reroute_point`](crate::nodegraph::GraphModel::insert_reroute_point). `way` is
/// the two ports and the middles of the points between them. The stubs are left out, which would draw
/// everything near a port to it.
pub fn insert_index(position: Vec2, way: &[Vec2]) -> usize {
    let pieces = way.windows(2).enumerate();
    let distances = pieces.map(|(at, ends)| (at, distance_to_segment(position, ends[0], ends[1])));
    let nearest = distances.min_by(|(_, a), (_, b)| a.total_cmp(b));
    nearest.map_or(0, |(at, _)| at)
}

/// `roundCorners` — replaces every corner by a quadratic Bézier of that many lines, which begins and ends
/// `radius` away from it. A line shorter than twice that gives half of its length to each corner.
pub fn round_corners(points: &[Vec2], radius: f32, segments: usize) -> Vec<Vec2> {
    let [first, .., last] = points else {
        return points.to_vec();
    };
    let segments = segments.max(1);
    let mut rounded = vec![*first];
    for corner in points.windows(3) {
        let [before, corner, after] = [corner[0], corner[1], corner[2]];
        let (back, ahead) = (before - corner, after - corner);
        let shorter = back.length().min(ahead.length());
        let (back, ahead) = (back.normalize_or_zero(), ahead.normalize_or_zero());
        let folds_back = back.perp_dot(ahead).abs() < 1e-4 && back.dot(ahead) > 0.999;
        if shorter < 1e-4 || folds_back {
            rounded.push(corner);
            continue;
        }
        let radius = radius.min(shorter * 0.5);
        let (enters, leaves) = (corner + back * radius, corner + ahead * radius);
        rounded.extend((0..=segments).map(|step| {
            let part = step as f32 / segments as f32;
            enters
                .lerp(corner, part)
                .lerp(corner.lerp(leaves, part), part)
        }));
    }
    rounded.push(*last);
    rounded
}

#[cfg(test)]
mod tests {
    use super::*;
    use PortOrientation::{Horizontal, Vertical};
    use WireRouteStyle::{Curved, Octilinear, Orthogonal};

    /// Forward and back, flat and steep, level, and next to nothing.
    const WAYS: [(Vec2, Vec2); 9] = [
        (Vec2::ZERO, Vec2::new(300.0, 80.0)),
        (Vec2::ZERO, Vec2::new(80.0, 300.0)),
        (Vec2::new(400.0, 100.0), Vec2::new(0.0, 300.0)),
        (Vec2::new(300.0, 50.0), Vec2::new(0.0, 50.0)),
        (Vec2::ZERO, Vec2::new(200.0, 200.0)),
        (Vec2::ZERO, Vec2::new(5.0, 400.0)),
        (Vec2::ZERO, Vec2::new(400.0, 3.0)),
        (Vec2::splat(10.0), Vec2::splat(11.0)),
        (Vec2::ZERO, Vec2::ZERO),
    ];

    fn sideways(style: WireRouteStyle, from: Vec2, to: Vec2) -> Vec<Vec2> {
        let route = route((from, Horizontal), (to, Horizontal), style, DEFAULT_MIN_JOG);
        assert_eq!(route[0], from);
        assert!(route.last().unwrap().distance(to) < EPSILON, "{route:?}");
        route
    }

    fn steps(points: &[Vec2]) -> Vec<Vec2> {
        points.windows(2).map(|ends| ends[1] - ends[0]).collect()
    }

    fn length(points: &[Vec2]) -> f32 {
        steps(points).iter().map(|step| step.length()).sum()
    }

    fn is_along_an_axis(step: &Vec2) -> bool {
        step.x.abs() < EPSILON || step.y.abs() < EPSILON
    }

    fn distance_to(points: &[Vec2], target: Vec2) -> f32 {
        let pieces = points.windows(2);
        let distances = pieces.map(|ends| distance_to_segment(target, ends[0], ends[1]));
        distances.fold(f32::INFINITY, f32::min)
    }

    #[test]
    fn a_style_keeps_to_its_directions() {
        for (from, to) in WAYS {
            let square = sideways(Orthogonal, from, to);
            assert!(steps(&square).iter().all(is_along_an_axis), "{square:?}");
            let cut = sideways(Octilinear, from, to);
            let is_eighth =
                |step: &Vec2| is_along_an_axis(step) || (step.x.abs() - step.y.abs()).abs() < 0.01;
            assert!(steps(&cut).iter().all(is_eighth), "{cut:?}");
            assert!(length(&cut) <= length(&square) + EPSILON, "a shortcut");
        }
    }

    #[test]
    fn octilinear_runs_and_crosses_as_the_angle_has_it() {
        let to = |x, y| sideways(Octilinear, Vec2::ZERO, Vec2::new(x, y));
        // Flatter than 45°: straight, across, straight.
        assert_eq!(
            to(300.0, 80.0)[1..3],
            [Vec2::new(110.0, 0.0), Vec2::new(190.0, 80.0)]
        );
        // Steeper: across, straight, across.
        assert_eq!(
            to(100.0, 400.0)[1..3],
            [Vec2::new(50.0, 50.0), Vec2::new(50.0, 350.0)]
        );
        assert_eq!(to(200.0, 200.0).len(), 2, "one diagonal");
        assert_eq!(to(260.0, 0.0).len(), 2, "one line");
    }

    #[test]
    fn a_wire_that_goes_back_clears_both_nodes() {
        for style in [Octilinear, Orthogonal, Curved] {
            let (from, to) = (Vec2::new(400.0, 100.0), Vec2::new(0.0, 300.0));
            let bounds = Area::around(sideways(style, from, to)).unwrap();
            assert!(bounds.max.x > from.x && bounds.min.x < to.x, "{style:?}");
        }
        let level = sideways(Octilinear, Vec2::new(300.0, 50.0), Vec2::new(0.0, 50.0));
        let bounds = Area::around(level).unwrap();
        assert_eq!(bounds.max.y, 50.0 + BACKWARD_DETOUR);
    }

    #[test]
    fn ports_above_and_below_swap_the_axes() {
        let (from, to) = (Vec2::ZERO, Vec2::new(80.0, 300.0));
        for style in [Octilinear, Orthogonal, Curved] {
            let down = route((from, Vertical), (to, Vertical), style, DEFAULT_MIN_JOG);
            let across = sideways(style, from, to.yx());
            let turned: Vec<_> = across.iter().map(|point| point.yx()).collect();
            assert_eq!(down, turned, "{style:?}");
        }
        let elbow = route((from, Horizontal), (to, Vertical), Orthogonal, 0.0);
        assert_eq!(elbow, [from, Vec2::new(80.0, 0.0), to]);
        let elbow = route((from, Vertical), (to, Horizontal), Orthogonal, 0.0);
        assert_eq!(elbow, [from, Vec2::new(0.0, 300.0), to]);
    }

    #[test]
    fn cuts_next_to_each_other_do_not_overlap() {
        let points = [(0.0, 0.0), (500.0, 0.0), (500.0, 10.0), (1000.0, 10.0)];
        let cut = chamfer_corners(&points.map(Vec2::from), f32::INFINITY);
        assert!(steps(&cut).iter().all(|step| step.x >= 0.0), "{cut:?}");
        let corner = [(0.0, 0.0), (500.0, 0.0), (500.0, 500.0)].map(Vec2::from);
        let cut = chamfer_corners(&corner, 10.0);
        assert_eq!(cut[1..3], [Vec2::new(490.0, 0.0), Vec2::new(500.0, 10.0)]);
    }

    #[test]
    fn only_points_that_change_nothing_are_dropped() {
        let simplified = |points: &[(f32, f32)]| simplify(points.iter().copied().map(Vec2::from));
        let corner = simplified(&[
            (0.0, 0.0),
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
        ]);
        assert_eq!(corner.len(), 3);
        let line = simplified(&[
            (0.0, 0.0),
            (5.0, 5.0),
            (10.0, 10.0),
            (20.0, 20.0),
            (20.0, 40.0),
        ]);
        assert_eq!(line[1], Vec2::splat(20.0));
        assert_eq!(
            simplified(&[(0.0, 0.0), (50.0, 0.0), (20.0, 0.0)]).len(),
            3,
            "a fold"
        );
        assert!(simplified(&[]).is_empty());
    }

    #[test]
    fn a_curve_is_the_cubic_it_stands_for() {
        // Said again here because it is the contract: control points half the way ahead, and 6.25 times
        // the root of the way back.
        for (from, to, reach) in [
            (Vec2::ZERO, Vec2::new(300.0, 200.0), 150.0),
            (
                Vec2::new(300.0, 0.0),
                Vec2::new(0.0, 150.0),
                6.25 * 300_f32.sqrt(),
            ),
        ] {
            let points = sideways(Curved, from, to);
            let (a, b) = (from + Vec2::X * reach, to - Vec2::X * reach);
            for step in 0..=400 {
                let t = f64::from(step) / 400.0;
                let on = |axis: usize| {
                    let at = [from, a, b, to].map(|p| f64::from(p[axis]));
                    crate::math::interpolations::cubic_bezier(t, at[0], at[1], at[2], at[3]) as f32
                };
                let stray = distance_to(&points, Vec2::new(on(0), on(1)));
                assert!(stray < 1.0, "{stray} at {t}");
            }
        }
    }

    #[test]
    fn a_curve_leaves_along_its_port_and_does_not_kink() {
        let points = sideways(Curved, Vec2::ZERO, Vec2::new(300.0, 200.0));
        let steps = steps(&points);
        for step in [steps[0], steps[steps.len() - 1]] {
            assert!(step.y.abs() < step.x * 0.2, "{step}");
        }
        for turn in steps.windows(2) {
            assert!(turn[0].angle_to(turn[1]).to_degrees().abs() < 20.0);
        }
        assert!(
            distance_to(&points, Vec2::new(150.0, 100.0)) < 1.0,
            "through the middle"
        );
    }

    #[test]
    fn a_curve_has_as_many_points_as_it_needs() {
        let count = |from, to| sideways(Curved, from, to).len();
        assert_eq!(
            count(Vec2::ZERO, Vec2::new(300.0, 0.0)),
            2,
            "a level one is a line"
        );
        let gentle = count(Vec2::ZERO, Vec2::new(400.0, 60.0));
        let hooked = count(Vec2::new(300.0, 0.0), Vec2::new(-300.0, 200.0));
        assert!(gentle < hooked, "{gentle} and {hooked}");
        assert!(count(Vec2::ZERO, Vec2::new(20_000.0, 9_000.0)) <= 65);

        // Twenty times as far back is not a loop twenty times as large.
        let bulge = |x: f32| {
            let ends = (
                (Vec2::new(x, 0.0), Horizontal),
                (Vec2::new(0.0, 50.0), Horizontal),
            );
            let points = route(ends.0, ends.1, Curved, 0.0);
            Area::around(points).unwrap().max.x - x
        };
        assert!(bulge(4000.0) > bulge(200.0) && bulge(4000.0) < bulge(200.0) * 6.0);
    }

    #[test]
    fn a_wire_leaves_by_its_stub() {
        let (from, to) = (
            WireEnd::loose(Vec2::ZERO),
            WireEnd::loose(Vec2::new(100.0, 50.0)),
        );
        let path = |style| WirePath::new(style, from, to, &[]).points;
        let stubs = [Vec2::new(15.0, 0.0), Vec2::new(85.0, 50.0)];
        assert_eq!(path(WireRouteStyle::Default)[1..3], stubs);
        assert_eq!(path(WireRouteStyle::Straight), [from.position, to.position]);
        for style in [Curved, Octilinear, Orthogonal] {
            let points = path(style);
            assert_eq!(points[..2], [from.position, stubs[0]], "{style:?}");
            assert_eq!(points[points.len() - 1], to.position);
        }
        // Out of the bottom of one node, and into the top of another.
        let down = WireEnd {
            axis: Vertical,
            stub: 20.0,
            ..from
        };
        let points = WirePath::new(WireRouteStyle::Default, down, to, &[]).points;
        assert_eq!(points[1], Vec2::new(0.0, 20.0));
    }

    #[test]
    fn a_wire_goes_through_both_dots_of_every_point_in_order() {
        let ends = [Vec2::ZERO, Vec2::new(400.0, 0.0)].map(WireEnd::loose);
        let dots = [
            [Vec2::new(100.0, 80.0), Vec2::new(113.0, 80.0)],
            [Vec2::new(250.0, -40.0), Vec2::new(263.0, -40.0)],
        ];
        for style in WireRouteStyle::ALL {
            let path = WirePath::new(style, ends[0], ends[1], &dots);
            let place = |dot: &Vec2| {
                let mut points = path.points.iter();
                points.position(|point| point.distance(*dot) < EPSILON)
            };
            let places: Vec<_> = dots.iter().flatten().map(place).collect();
            assert!(places.iter().all(Option::is_some) && places.is_sorted());
            assert_eq!(places[1], places[0].map(|at| at + 1), "straight across");
        }
    }

    #[test]
    fn a_wire_through_one_spot_is_still_a_line() {
        // All of it on top of each other: a reroute point dropped on the port it comes from.
        let end = WireEnd::loose(Vec2::splat(7.0));
        let dots = [[end.position; 2]];
        for style in WireRouteStyle::ALL {
            let path = WirePath::new(style, end, end, &dots);
            assert!(path.points.len() >= 2);
            for point in path.points.iter().chain(&path.drawn(false)) {
                assert!(point.is_finite(), "{style:?}: {path:?}");
            }
            assert!(path.is_hit(end.position));
        }
    }

    #[test]
    fn the_pointer_hits_the_line_and_not_the_box_around_it() {
        let ends = [Vec2::ZERO, Vec2::new(100.0, 100.0)].map(WireEnd::loose);
        let path = WirePath::new(WireRouteStyle::Straight, ends[0], ends[1], &[]);
        assert!(path.is_hit(Vec2::new(50.0, 51.0)) && !path.is_hit(Vec2::new(50.0, 53.0)));
        assert!(!path.is_hit(Vec2::new(102.0, 102.0)), "past its end");
        assert_eq!(
            path.bounds(),
            Area::new(Vec2::splat(-2.0), Vec2::splat(104.0))
        );

        let boxed = |x, y, size| Area::new(Vec2::new(x, y), Vec2::splat(size));
        assert!(path.overlaps(boxed(40.0, 40.0, 5.0)), "right through");
        assert!(path.overlaps(boxed(-10.0, -10.0, 200.0)), "all of it");
        assert!(
            !path.overlaps(boxed(60.0, 10.0, 30.0)),
            "in its box, and beside it"
        );
    }

    #[test]
    fn a_new_point_bends_the_piece_it_is_nearest_to() {
        let way = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)].map(Vec2::from);
        assert_eq!(insert_index(Vec2::new(50.0, 5.0), &way), 0);
        assert_eq!(insert_index(Vec2::new(95.0, 60.0), &way), 1);
        assert_eq!(insert_index(Vec2::new(200.0, 300.0), &way), 1);
        assert_eq!(insert_index(Vec2::ZERO, &way[..1]), 0);
    }

    #[test]
    fn rounding_keeps_the_ends_and_stays_inside_the_corner() {
        let corner = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)].map(Vec2::from);
        let rounded = round_corners(&corner, 6.0, 8);
        assert_eq!(rounded.len(), 2 + 9);
        assert_eq!((rounded[0], rounded[10]), (corner[0], corner[2]));
        assert_eq!(
            (rounded[1], rounded[9]),
            (Vec2::new(94.0, 0.0), Vec2::new(100.0, 6.0))
        );
        assert_eq!(rounded[5], Vec2::new(98.5, 1.5), "the middle of the Bézier");

        // Two corners on a short line share it.
        let zigzag = [(0.0, 0.0), (50.0, 0.0), (50.0, 4.0), (100.0, 4.0)].map(Vec2::from);
        let rounded = round_corners(&zigzag, 6.0, 1);
        assert_eq!(rounded[2], rounded[3]);
        // One that folds back has no corner to round, and two points have none at all.
        let fold = [(0.0, 0.0), (50.0, 0.0), (20.0, 0.0)].map(Vec2::from);
        assert_eq!(round_corners(&fold, 6.0, 8), fold);
        assert_eq!(round_corners(&fold[..2], 6.0, 8), fold[..2]);
        assert!(round_corners(&[], 6.0, 8).is_empty());
    }
}
