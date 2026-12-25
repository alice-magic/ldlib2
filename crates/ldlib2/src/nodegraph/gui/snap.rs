//! `gui/snap/` and `SnapGuideElement` — where something that is dragged should land, and the lines that
//! say why.
//!
//! Pure geometry: boxes in, an offset and lines out. The five classes are one file because none of them
//! is of use without the others. An axis is an index into a [`Vec2`] here, 0 for x and 1 for y, so what
//! Java writes as `horizontal ? rect.x : rect.y` in eight places is `rect.min[axis]`.
//!
//! The rules are Java's. Each axis is solved by itself, for a node can be level with one neighbour and in
//! a column with another. Lining up with a neighbour goes before the grid wherever one is in reach, even
//! if the grid is nearer: the one is something the user is trying to do, the other a default.
//!
//! **Deviations.** A distance that is no number, from a node at infinity, does not snap. In Java the node
//! is then nowhere. [`SnapSettings`] has an `Option` where Java has a flag next to a number.

use glam::Vec2;

use super::area::Area;

/// How far two coordinates may be apart and still be the same.
const EPSILON: f32 = 1e-3;

/// `SnapAnchor` — the places along an axis a box can be lined up by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SnapAnchor {
    /// `START` — its left edge, or its top.
    Start,
    /// `END` — its right edge, or its bottom.
    End,
    /// `CENTER`.
    Center,
}

impl SnapAnchor {
    /// `ANCHORS`, in the order a tie is broken: an edge looks more deliberate than a middle.
    pub const ALL: [Self; 3] = [Self::Start, Self::End, Self::Center];

    /// `of` — where it is on `area`, along x for an `axis` of 0 and along y for 1.
    pub fn of(self, area: Area, axis: usize) -> f32 {
        match self {
            Self::Start => area.min[axis],
            Self::End => area.max[axis],
            Self::Center => area.center()[axis],
        }
    }
}

/// `alignThreshold` and `searchRange`, in canvas units. Both are given on screen and divided by the
/// zoom, so that a snap feels the same at any.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    /// `alignThreshold` — how near an edge has to be before it grabs.
    pub threshold: f32,
    /// `searchRange` — how far away, across the guide, a neighbour may be.
    pub range: f32,
}

/// `SnapSettings`. The default snaps to nothing, which is Java's `NONE`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SnapSettings {
    /// `gridSize`, with `grid` set. One that is not positive counts as none.
    pub grid: Option<f32>,
    /// How to line up with others, with `align` set.
    pub align: Option<Reach>,
}

/// `SnapGuide` — a line that something was lined up with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapGuide {
    /// `vertical` — whether it runs up and down.
    pub vertical: bool,
    /// `position` — its x when it is vertical, or else its y.
    pub position: f32,
    /// `start` — where on the other axis it begins.
    pub start: f32,
    /// `end` — and where it ends. It covers what is dragged and all that is lined up with it.
    pub end: f32,
    /// `anchor` — which part of what is dragged is on it.
    pub anchor: SnapAnchor,
}

impl SnapGuide {
    /// `guideColor`. Not of the theme, for it has to stand out from it.
    pub const COLOR: i32 = 0xFFFF_3D7F_u32 as i32;
    /// `guideWidth`, in pixels on screen.
    pub const WIDTH: f32 = 1.0;
    /// `capLength`, in pixels on screen.
    pub const CAP: f32 = 5.0;

    /// `line` and `caps` — the guide, and a tick across each of its ends that reaches `cap` to both
    /// sides. Without those one can see what column it is, but not who is in it.
    pub fn lines(&self, cap: f32) -> [[Vec2; 2]; 3] {
        let at = |across: f32, along: f32| {
            if self.vertical {
                Vec2::new(across, along)
            } else {
                Vec2::new(along, across)
            }
        };
        let tick = |along| {
            [
                at(self.position - cap, along),
                at(self.position + cap, along),
            ]
        };
        let line = [at(self.position, self.start), at(self.position, self.end)];
        [line, tick(self.start), tick(self.end)]
    }
}

/// `SnapResult`. The default is `NONE`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SnapResult {
    /// `offsetX` and `offsetY` — how far to move it for it to be lined up.
    pub offset: Vec2,
    /// `guides` — at most one for each axis, and none for the grid: those would flash all the time.
    pub guides: Vec<SnapGuide>,
}

/// `AxisSnap` — what to do along one axis.
#[derive(Clone, Copy)]
struct AxisSnap {
    delta: f32,
    line: f32,
    anchor: SnapAnchor,
}

impl AxisSnap {
    /// `beats` — the nearer one wins, and of two as near the first in [`SnapAnchor::ALL`].
    fn beats(self, other: Self) -> bool {
        let farther = self.delta.abs() - other.delta.abs();
        if farther.abs() > EPSILON {
            return farther < 0.0;
        }
        self.anchor < other.anchor
    }

    fn best(candidates: impl Iterator<Item = Self>) -> Option<Self> {
        let finite = candidates.filter(|candidate| candidate.delta.is_finite());
        finite.reduce(|best, next| if next.beats(best) { next } else { best })
    }
}

/// `SnapEngine.snap` — where `moving`, which is where the pointer has it, should go. `targets` are the
/// others, and must not have it among them: it would stay where it is for ever.
pub fn snap(moving: Area, targets: &[Area], settings: SnapSettings) -> SnapResult {
    let aligned = [0, 1].map(|axis| {
        let reach = settings.align.filter(|reach| reach.threshold > 0.0);
        reach.and_then(|reach| Some((align(moving, targets, reach, axis)?, reach)))
    });
    let offset = [0, 1].map(|axis| {
        let snap = aligned[axis].map(|(snap, _)| snap);
        let grid = settings.grid.filter(|size| *size > 0.0);
        let snap = snap.or_else(|| to_grid(moving, grid?, axis));
        snap.map_or(0.0, |snap| snap.delta)
    });
    let offset = Vec2::from(offset);
    let snapped = moving.moved(offset);
    let guides = aligned.into_iter().enumerate();
    let guides = guides
        .filter_map(|(axis, aligned)| aligned.map(|(snap, reach)| (axis, snap, reach)))
        .map(|(axis, snap, reach)| guide(axis, snap, snapped, targets, reach));
    SnapResult {
        offset,
        guides: guides.collect(),
    }
}

/// `bestElementSnap`.
fn align(moving: Area, targets: &[Area], reach: Reach, axis: usize) -> Option<AxisSnap> {
    let near = targets
        .iter()
        .filter(|target| is_near(moving, **target, axis, reach.range));
    let lines = near.flat_map(|target| SnapAnchor::ALL.map(|anchor| anchor.of(*target, axis)));
    let candidates = lines.flat_map(|line| {
        SnapAnchor::ALL.map(|anchor| AxisSnap {
            delta: line - anchor.of(moving, axis),
            line,
            anchor,
        })
    });
    AxisSnap::best(candidates.filter(|snap| snap.delta.abs() <= reach.threshold))
}

/// `bestGridSnap` — by whichever anchor is nearest to a line, and not always by the corner up left.
fn to_grid(moving: Area, size: f32, axis: usize) -> Option<AxisSnap> {
    AxisSnap::best(SnapAnchor::ALL.into_iter().map(|anchor| {
        let own = anchor.of(moving, axis);
        let line = round_to(own, size);
        AxisSnap {
            delta: line - own,
            line,
            anchor,
        }
    }))
}

/// The multiple of `size` nearest to `value`. Halfway goes up, as `Math.round` has it, below zero too.
pub(super) fn round_to(value: f32, size: f32) -> f32 {
    (value / size + 0.5).floor() * size
}

/// `isNearby` — whether the gap between the two, across the guide, is no more than `range`.
fn is_near(moving: Area, target: Area, axis: usize, range: f32) -> bool {
    let across = 1 - axis;
    let after = moving.min[across] - target.max[across];
    let before = target.min[across] - moving.max[across];
    after.max(before) <= range
}

/// `buildGuide` — the line through `snapped` and every neighbour on it.
fn guide(axis: usize, snap: AxisSnap, snapped: Area, targets: &[Area], reach: Reach) -> SnapGuide {
    let is_on_line = |target: &&Area| {
        let mut anchors = SnapAnchor::ALL.into_iter();
        is_near(snapped, **target, axis, reach.range)
            && anchors.any(|anchor| (anchor.of(**target, axis) - snap.line).abs() <= EPSILON)
    };
    let on_line = targets.iter().filter(is_on_line).copied();
    let all = on_line.fold(snapped, Area::union);
    SnapGuide {
        vertical: axis == 0,
        position: snap.line,
        start: all.min[1 - axis],
        end: all.max[1 - axis],
        anchor: snap.anchor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x: f32, y: f32, width: f32, height: f32) -> Area {
        Area::new(Vec2::new(x, y), Vec2::new(width, height))
    }

    fn grid(size: f32) -> SnapSettings {
        SnapSettings {
            grid: Some(size),
            align: None,
        }
    }

    fn within(threshold: f32, range: f32) -> SnapSettings {
        SnapSettings {
            grid: None,
            align: Some(Reach { threshold, range }),
        }
    }

    #[test]
    fn the_grid_pulls_the_edge_nearest_to_a_line() {
        let result = snap(area(20.0, 0.0, 27.0, 10.0), &[], grid(16.0));
        assert_eq!(
            result.offset.x, 1.0,
            "the right edge, and not the left by 4"
        );
        assert!(result.guides.is_empty());

        // All three anchors are 6 off: the leading edge has it.
        let result = snap(area(10.0, 0.0, 32.0, 10.0), &[], grid(16.0));
        assert_eq!(result.offset.x, 6.0);
        // On y the middle is nearest, at 48.5.
        let result = snap(area(20.0, 35.0, 27.0, 27.0), &[], grid(16.0));
        assert_eq!(result.offset, Vec2::new(1.0, -0.5));
        // A point is a box too.
        let result = snap(area(15.0, 15.0, 0.0, 0.0), &[], grid(16.0));
        assert_eq!(result.offset, Vec2::ONE);
    }

    #[test]
    fn what_makes_no_sense_does_not_snap() {
        let moving = area(13.0, 7.0, 20.0, 20.0);
        for settings in [
            SnapSettings::default(),
            grid(0.0),
            grid(-8.0),
            within(0.0, 100.0),
        ] {
            assert_eq!(snap(moving, &[moving], settings), SnapResult::default());
        }
        let lost = area(f32::INFINITY, 0.0, 10.0, 16.0);
        assert_eq!(snap(lost, &[], grid(16.0)).offset, Vec2::ZERO);
        assert_eq!(snap(moving, &[lost], within(8.0, 1e9)).offset.x, 0.0);
    }

    #[test]
    fn halfway_goes_the_same_way_on_both_sides_of_zero() {
        assert_eq!(
            [8.0, -8.0, -9.0].map(|v| round_to(v, 16.0)),
            [16.0, 0.0, -16.0]
        );
    }

    #[test]
    fn any_edge_lines_up_with_any_edge() {
        let moving = area(100.0, 0.0, 50.0, 30.0);
        let to = |target| {
            let result = snap(moving, &[target], within(8.0, 1000.0));
            let guide = result.guides[0];
            assert!(guide.vertical);
            (result.offset.x, guide.position, guide.anchor)
        };
        let left = to(area(103.0, 200.0, 50.0, 30.0));
        assert_eq!(left, (3.0, 103.0, SnapAnchor::Start));
        let butted = to(area(152.0, 100.0, 40.0, 30.0));
        assert_eq!(butted, (2.0, 152.0, SnapAnchor::End));
        let middle = to(area(110.0, 100.0, 34.0, 30.0));
        assert_eq!(middle, (2.0, 127.0, SnapAnchor::Center));
    }

    #[test]
    fn each_axis_has_its_own_neighbour() {
        let moving = area(100.0, 100.0, 50.0, 30.0);
        let column = area(97.0, 600.0, 50.0, 30.0);
        let row = area(700.0, 103.0, 50.0, 30.0);
        let result = snap(moving, &[column, row], within(8.0, 1000.0));
        assert_eq!(result.offset, Vec2::new(-3.0, 3.0));
        assert_eq!(result.guides.len(), 2);
        assert!(result.guides[0].vertical && !result.guides[1].vertical);
    }

    #[test]
    fn only_what_is_near_counts_and_the_nearest_wins() {
        let moving = area(100.0, 0.0, 50.0, 30.0);
        let far_off = area(140.0, 200.0, 50.0, 30.0);
        assert!(
            snap(moving, &[far_off], within(8.0, 1000.0))
                .guides
                .is_empty()
        );
        let down_the_canvas = area(103.0, 5000.0, 50.0, 30.0);
        let result = snap(moving, &[down_the_canvas], within(8.0, 400.0));
        assert_eq!(result, SnapResult::default());

        let (far, near) = (
            area(106.0, 100.0, 50.0, 30.0),
            area(101.0, 200.0, 50.0, 30.0),
        );
        assert_eq!(
            snap(moving, &[far, near], within(8.0, 1000.0)).offset.x,
            1.0
        );
    }

    #[test]
    fn a_neighbour_goes_before_the_grid() {
        let both = SnapSettings {
            grid: Some(16.0),
            ..within(8.0, 1000.0)
        };
        // 16 is one away, and the neighbour three. On y there is only the grid.
        let moving = area(15.0, 20.0, 50.0, 30.0);
        let result = snap(moving, &[area(18.0, 600.0, 50.0, 30.0)], both);
        assert_eq!(result.offset, Vec2::new(3.0, -2.0));
        assert_eq!(result.guides.len(), 1);
    }

    #[test]
    fn a_guide_runs_through_everyone_on_the_line_in_reach() {
        let moving = area(100.0, 300.0, 50.0, 30.0);
        let column = [0.0, 500.0, 900.0, 9000.0].map(|y| area(103.0, y, 50.0, 30.0));
        let guide = snap(moving, &column, within(8.0, 1000.0)).guides[0];
        assert_eq!((guide.start, guide.end), (0.0, 930.0));

        // Measured where it lands, and not where the pointer is: y moves by -4 as well.
        let moving = area(100.0, 104.0, 50.0, 30.0);
        let targets = [
            area(103.0, 500.0, 50.0, 30.0),
            area(600.0, 100.0, 50.0, 30.0),
        ];
        let result = snap(moving, &targets, within(8.0, 1000.0));
        assert_eq!((result.offset.y, result.guides[0].start), (-4.0, 100.0));
    }

    #[test]
    fn a_guide_is_drawn_with_a_tick_at_each_end() {
        let guide = SnapGuide {
            vertical: true,
            position: 10.0,
            start: 0.0,
            end: 100.0,
            anchor: SnapAnchor::Start,
        };
        let [line, first, last] = guide.lines(5.0);
        assert_eq!(line, [Vec2::new(10.0, 0.0), Vec2::new(10.0, 100.0)]);
        assert_eq!(first, [Vec2::new(5.0, 0.0), Vec2::new(15.0, 0.0)]);
        assert_eq!(last, [Vec2::new(5.0, 100.0), Vec2::new(15.0, 100.0)]);
        let level = SnapGuide {
            vertical: false,
            ..guide
        };
        assert_eq!(
            level.lines(5.0)[0],
            [Vec2::new(0.0, 10.0), Vec2::new(100.0, 10.0)]
        );
    }
}
