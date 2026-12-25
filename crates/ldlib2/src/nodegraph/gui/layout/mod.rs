//! `gui/layout/` — arranging nodes by themselves. Boxes and the wires between them in, positions out.
//!
//! Java has an interface with four classes under it, and an enum that makes them. Nothing else ever
//! implements it, so the enum is all there is: [`GraphLayoutAlgorithm::arrange`]. `ComponentwiseLayout`,
//! a decorator around one of the four, is a function that takes the other as an argument.
//!
//! Everything is written for a graph that flows from left to right. One that flows down is the same with
//! x and y swapped, and is swapped on the way in and back on the way out: that replaces
//! [`LayoutDirection`] as an argument of `flowSize`, `crossSize`, `flow`, `cross` and their setters.
//!
//! The result is not anywhere in particular. Whoever asked moves it to where it should be, see
//! [`Command::AutoLayout`](super::command::Command::AutoLayout).
//!
//! **Deviations.**
//!
//! - `LayoutOptions.seed` is a [`Rng`] passed in. The same one in the same state gives the same layout.
//! - A box has no `id`. It is its place in the list, which is what Java's edges go by anyway.
//! - [`LayoutEdge`]'s offsets are `Option`, where Java has a `NaN` for an unknown one.

mod layered;

use glam::Vec2;

use super::area::Area;
use super::snap::round_to;
use crate::utils::rng::Rng;

/// `TARGET_ASPECT` — how much wider than high the parts of a graph are packed. Screens are.
const TARGET_ASPECT: f32 = 1.6;
/// Below this two boxes are on top of each other, and there is no way that leads apart.
const TOO_NEAR: f32 = 1e-3;
/// How often boxes that overlap are pushed apart at most.
const SEPARATION_PASSES: usize = 24;

/// `GraphLayoutAlgorithm`, in the order they are most often right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphLayoutAlgorithm {
    /// `LAYERED` — in columns along the flow, after Sugiyama. For anything data flows through.
    Layered,
    /// `GRID` — in rows, whatever the wires do. For a heap of nodes without any.
    Grid,
    /// `FORCE_DIRECTED` — nodes push each other away and wires pull, after Fruchterman and Reingold. For
    /// a graph that goes in circles, where there is no flow to find.
    ForceDirected,
}

/// `LayoutDirection` — which way the graph flows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutDirection {
    /// `LEFT_RIGHT`, for ports at the sides of their nodes.
    #[default]
    LeftRight,
    /// `TOP_BOTTOM`, for ports above and below.
    TopBottom,
}

/// `LayoutBox` — something to move: a node, or a placemat with what is on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutBox {
    /// `width` and `height`.
    pub size: Vec2,
    /// `x` and `y`: where it is, and afterwards where it should be.
    pub position: Vec2,
}

impl LayoutBox {
    fn area(&self) -> Area {
        Area::new(self.position, self.size)
    }

    fn swapped(self) -> Self {
        Self {
            size: Vec2::new(self.size.y, self.size.x),
            position: Vec2::new(self.position.y, self.position.x),
        }
    }
}

/// `LayoutEdge` — a wire, between two boxes by their place in the list. One that leads nowhere or back to
/// where it started is ignored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutEdge {
    /// `from`.
    pub from: usize,
    /// `to`.
    pub to: usize,
    /// `fromOffset` — how far down its box the port is, or how far along when the graph flows down. That
    /// is what makes wires come out straight, and not the boxes level. `None` for the middle.
    pub from_offset: Option<f32>,
    /// `toOffset`.
    pub to_offset: Option<f32>,
}

impl LayoutEdge {
    /// One between the middles of two boxes.
    pub fn new(from: usize, to: usize) -> Self {
        Self {
            from,
            to,
            from_offset: None,
            to_offset: None,
        }
    }
}

/// `LayoutOptions`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutOptions {
    /// `direction`.
    pub direction: LayoutDirection,
    /// `layerSpacing` — between two columns.
    pub layer_spacing: f32,
    /// `nodeSpacing` — between two nodes in one.
    pub node_spacing: f32,
    /// `iterations` — how long to look for something better.
    pub iterations: usize,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            direction: LayoutDirection::LeftRight,
            layer_spacing: 80.0,
            node_spacing: 32.0,
            iterations: 8,
        }
    }
}

impl GraphLayoutAlgorithm {
    /// `values()`, for a menu.
    pub const ALL: [Self; 3] = [Self::Layered, Self::Grid, Self::ForceDirected];

    /// `getTranslationKey`.
    pub const fn translation_key(self) -> &'static str {
        match self {
            Self::Layered => "graph.layout.layered",
            Self::Grid => "graph.layout.grid",
            Self::ForceDirected => "graph.layout.force_directed",
        }
    }

    /// `create().layout` — moves the boxes.
    pub fn arrange(
        self,
        boxes: &mut [LayoutBox],
        edges: &[LayoutEdge],
        options: &LayoutOptions,
        rng: &mut Rng,
    ) {
        let is_inside = |edge: &&LayoutEdge| {
            edge.from != edge.to && edge.from < boxes.len() && edge.to < boxes.len()
        };
        let edges: Vec<_> = edges.iter().filter(is_inside).copied().collect();
        let swaps = options.direction == LayoutDirection::TopBottom;
        let swap = |boxes: &mut [LayoutBox]| {
            for one in boxes.iter_mut().filter(|_| swaps) {
                *one = one.swapped();
            }
        };
        swap(boxes);
        match self {
            Self::Layered => layered::arrange(boxes, &edges, options),
            Self::Grid => grid(boxes, options),
            Self::ForceDirected => by_component(boxes, &edges, options, |boxes, edges| {
                force_directed(boxes, edges, options, rng);
            }),
        }
        swap(boxes);
    }
}

/// `GridLayout` — in reading order, so that it tidies what is there and does not shuffle it. A column is
/// as wide as its widest box, and a row as high as its highest.
fn grid(boxes: &mut [LayoutBox], options: &LayoutOptions) {
    let count = boxes.len();
    if count == 0 {
        return;
    }
    // Rows that are a few pixels out of line are still rows.
    let band = boxes.iter().map(|one| one.size.y).sum::<f32>() / count as f32;
    let band = band.max(1.0);
    let row_of = |at: &usize| round_to(boxes[*at].position.y, band);
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by(|a, b| {
        let in_row = boxes[*a].position.x.total_cmp(&boxes[*b].position.x);
        row_of(a).total_cmp(&row_of(b)).then(in_row)
    });

    let columns = (count as f32).sqrt().ceil() as usize;
    let mut widths = vec![0.0_f32; columns];
    let mut heights = vec![0.0_f32; count.div_ceil(columns)];
    for (place, at) in order.iter().enumerate() {
        let size = boxes[*at].size;
        let (width, height) = (&mut widths[place % columns], &mut heights[place / columns]);
        *width = width.max(size.x);
        *height = height.max(size.y);
    }
    let starts = |extents: &[f32], spacing: f32| -> Vec<f32> {
        let start = |next: &mut f32, extent: &f32| {
            let start = *next;
            *next += extent + spacing;
            Some(start)
        };
        extents.iter().scan(0.0, start).collect()
    };
    let lefts = starts(&widths, options.layer_spacing);
    let tops = starts(&heights, options.node_spacing);
    for (place, at) in order.iter().enumerate() {
        boxes[*at].position = Vec2::new(lefts[place % columns], tops[place / columns]);
    }
}

/// `ForceDirectedLayout`. It starts from a circle and not from where the boxes are: a mess only turns
/// into another, and two boxes in one place do not know which way to go.
fn force_directed(
    boxes: &mut [LayoutBox],
    edges: &[LayoutEdge],
    options: &LayoutOptions,
    rng: &mut Rng,
) {
    let count = boxes.len();
    if count < 2 {
        boxes.iter_mut().for_each(|one| one.position = Vec2::ZERO);
        return;
    }
    let average = boxes.iter().map(|one| one.size).sum::<Vec2>() / count as f32;
    let cell = average + options.node_spacing;
    let link = (cell.x * cell.y).sqrt() + options.layer_spacing * 0.25;
    let radius = link * (count as f32).sqrt();
    let mut jitter = || Vec2::new(rng.next_f32() - 0.5, rng.next_f32() - 0.5);
    let mut centers: Vec<Vec2> = (0..count)
        .map(|at| {
            // A perfect ring pushes evenly, and stays one.
            let angle = std::f32::consts::TAU * at as f32 / count as f32;
            Vec2::from_angle(angle) * radius + jitter() * link
        })
        .collect();

    let steps = (options.iterations * 40).max(60);
    for step in 0..steps {
        let mut forces = vec![Vec2::ZERO; count];
        for a in 0..count {
            for b in a + 1..count {
                let mut apart = centers[a] - centers[b];
                let mut distance = apart.length();
                if distance < TOO_NEAR {
                    apart = jitter();
                    distance = TOO_NEAR;
                }
                let push = apart / distance * (link * link / distance);
                forces[a] += push;
                forces[b] -= push;
            }
        }
        for edge in edges {
            let apart = centers[edge.from] - centers[edge.to];
            let pull = apart * (apart.length() / link);
            forces[edge.from] -= pull;
            forces[edge.to] += pull;
        }
        // Ever smaller steps, so that it comes to rest.
        let left = 1.0 - step as f32 / (steps + 1) as f32;
        for (center, force) in centers.iter_mut().zip(forces) {
            *center += force.clamp_length_max(radius / 3.0 * left);
        }
    }
    for (one, center) in boxes.iter_mut().zip(centers) {
        one.position = center - one.size / 2.0;
    }
    separate(boxes, options.node_spacing);
}

/// `separate` — pushes boxes that overlap apart, along the axis that takes less. The simulation knows
/// only their middles.
fn separate(boxes: &mut [LayoutBox], spacing: f32) {
    for _ in 0..SEPARATION_PASSES {
        let mut has_moved = false;
        for a in 0..boxes.len() {
            for b in a + 1..boxes.len() {
                let apart = boxes[b].area().center() - boxes[a].area().center();
                let overlap = (boxes[a].size + boxes[b].size) / 2.0 + spacing - apart.abs();
                if overlap.cmple(Vec2::ZERO).any() {
                    continue;
                }
                has_moved = true;
                let axis = usize::from(overlap.x >= overlap.y);
                let push = overlap[axis] / 2.0;
                let push = if apart[axis] >= 0.0 { push } else { -push };
                boxes[a].position[axis] -= push;
                boxes[b].position[axis] += push;
            }
        }
        if !has_moved {
            return;
        }
    }
}

/// `ComponentwiseLayout` — arranges each connected part by itself, and packs the results next to each
/// other. Two parts have nothing between them that pulls, so together they fly apart.
fn by_component(
    boxes: &mut [LayoutBox],
    edges: &[LayoutEdge],
    options: &LayoutOptions,
    mut arrange: impl FnMut(&mut [LayoutBox], &[LayoutEdge]),
) {
    let component_of = components(boxes.len(), edges);
    let count = component_of.iter().max().map_or(0, |last| last + 1);
    if count <= 1 {
        return arrange(boxes, edges);
    }
    let mut frames = Vec::with_capacity(count);
    for component in 0..count {
        let members: Vec<usize> = (0..boxes.len())
            .filter(|at| component_of[*at] == component)
            .collect();
        let mut own: Vec<_> = members.iter().map(|at| boxes[*at]).collect();
        // No wire leads from one part to another, or they would be one.
        let inside = edges.iter().filter_map(|edge| {
            Some(LayoutEdge {
                from: members.binary_search(&edge.from).ok()?,
                to: members.binary_search(&edge.to).ok()?,
                ..*edge
            })
        });
        arrange(&mut own, &inside.collect::<Vec<_>>());
        let around = own.iter().map(LayoutBox::area).reduce(Area::union);
        frames.push((around.unwrap_or_default(), members, own));
    }

    // `pack`: in rows, the highest first, each about as long as makes the whole a good shape.
    frames.sort_by(|(a, ..), (b, ..)| b.size().y.total_cmp(&a.size().y));
    let sizes = || frames.iter().map(|(area, ..)| area.size());
    let widest = sizes().map(|size| size.x).fold(0.0, f32::max);
    let content: f32 = sizes().map(Vec2::element_product).sum();
    let row_width = widest.max((content * TARGET_ASPECT).sqrt());
    let gutter = options.node_spacing + options.layer_spacing / 2.0;
    let (mut corner, mut row_height) = (Vec2::ZERO, 0.0_f32);
    for (area, members, own) in frames {
        let size = area.size();
        if corner.x > 0.0 && corner.x + size.x > row_width {
            corner = Vec2::new(0.0, corner.y + row_height + gutter);
            row_height = 0.0;
        }
        for (at, one) in members.into_iter().zip(own) {
            boxes[at].position = one.position - area.min + corner;
        }
        corner.x += size.x + gutter;
        row_height = row_height.max(size.y);
    }
}

/// `components` — which connected part each box is in, by a number from 0. The first box of a part has a
/// lower one than that of the next.
fn components(count: usize, edges: &[LayoutEdge]) -> Vec<usize> {
    let mut linked = vec![Vec::new(); count];
    for edge in edges {
        linked[edge.from].push(edge.to);
        linked[edge.to].push(edge.from);
    }
    let mut component_of = vec![usize::MAX; count];
    let mut next = 0;
    for first in 0..count {
        if component_of[first] != usize::MAX {
            continue;
        }
        let mut stack = vec![first];
        while let Some(at) = stack.pop() {
            if component_of[at] == usize::MAX {
                component_of[at] = next;
                stack.extend(&linked[at]);
            }
        }
        next += 1;
    }
    component_of
}

#[cfg(test)]
mod fixture {
    use super::*;

    pub fn boxes(count: usize, width: f32, height: f32) -> Vec<LayoutBox> {
        let size = Vec2::new(width, height);
        let position = Vec2::ZERO;
        vec![LayoutBox { size, position }; count]
    }

    pub fn placed(width: f32, height: f32, x: f32, y: f32) -> LayoutBox {
        LayoutBox {
            size: Vec2::new(width, height),
            position: Vec2::new(x, y),
        }
    }

    pub fn edges(pairs: &[(usize, usize)]) -> Vec<LayoutEdge> {
        let edge = |(from, to): &(usize, usize)| LayoutEdge::new(*from, *to);
        pairs.iter().map(edge).collect()
    }

    pub fn arrange(
        algorithm: GraphLayoutAlgorithm,
        boxes: &mut [LayoutBox],
        pairs: &[(usize, usize)],
    ) {
        let options = LayoutOptions::default();
        algorithm.arrange(boxes, &edges(pairs), &options, &mut Rng::from_seed(0x5EED));
    }

    #[track_caller]
    pub fn assert_apart(boxes: &[LayoutBox]) {
        for (at, one) in boxes.iter().enumerate() {
            assert!(one.position.is_finite());
            for other in &boxes[at + 1..] {
                let is_apart = !one.area().grown(-1e-3).overlaps(other.area());
                assert!(is_apart, "{one:?} is on {other:?}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::GraphLayoutAlgorithm::{ForceDirected, Grid};
    use super::fixture::{arrange, assert_apart, boxes, edges, placed};
    use super::*;

    const TWO_CHAINS: [(usize, usize); 6] = [(0, 1), (1, 2), (2, 3), (4, 5), (5, 6), (6, 7)];

    fn extent(boxes: &[LayoutBox]) -> f32 {
        let around = boxes.iter().map(LayoutBox::area).reduce(Area::union);
        around.unwrap().size().element_product()
    }

    #[test]
    fn nothing_and_wires_to_nowhere_are_fine() {
        for algorithm in GraphLayoutAlgorithm::ALL {
            arrange(algorithm, &mut [], &[(0, 1)]);
            let mut one = boxes(1, 100.0, 40.0);
            arrange(algorithm, &mut one, &[(0, 0), (0, 99), (7, 0)]);
            assert_eq!(one[0].position, Vec2::ZERO, "{algorithm:?}");
        }
    }

    #[test]
    fn a_grid_is_about_square_with_room_for_what_is_in_it() {
        let mut nine = boxes(9, 100.0, 40.0);
        arrange(Grid, &mut nine, &[]);
        assert_apart(&nine);
        assert_eq!(nine[8].position, Vec2::new(2.0 * 180.0, 2.0 * 72.0));

        let mut mixed = [
            placed(50.0, 40.0, 0.0, 0.0),
            placed(300.0, 40.0, 100.0, 0.0),
            placed(80.0, 40.0, 0.0, 200.0),
            placed(50.0, 40.0, 100.0, 200.0),
        ];
        arrange(Grid, &mut mixed, &[]);
        assert_eq!(
            mixed[1].position.x,
            80.0 + 80.0,
            "past the widest of its column"
        );
        assert_eq!(mixed[3].position.x, mixed[1].position.x);
    }

    #[test]
    fn a_grid_keeps_the_reading_order() {
        // A few pixels up or down do not make another row.
        let mut row = [
            placed(100.0, 40.0, 600.0, 1.0),
            placed(100.0, 40.0, 200.0, 3.0),
            placed(100.0, 40.0, 400.0, -2.0),
            placed(100.0, 40.0, 0.0, 0.0),
        ];
        arrange(Grid, &mut row, &[]);
        let at = row.map(|one| (one.position.x > 0.0, one.position.y > 0.0));
        assert_eq!(
            at,
            [(true, true), (true, false), (false, true), (false, false)]
        );
    }

    #[test]
    fn a_grid_that_flows_down_is_the_same_on_its_side() {
        let mut across = boxes(5, 100.0, 40.0);
        let mut down = boxes(5, 40.0, 100.0);
        arrange(Grid, &mut across, &[]);
        let options = LayoutOptions {
            direction: LayoutDirection::TopBottom,
            ..LayoutOptions::default()
        };
        Grid.arrange(&mut down, &[], &options, &mut Rng::default());
        let swapped: Vec<_> = down.into_iter().map(LayoutBox::swapped).collect();
        assert_eq!(swapped, across);
    }

    #[test]
    fn forces_end_with_everything_apart() {
        // They all start in one place.
        let mut ring = boxes(14, 120.0, 60.0);
        let mut wires: Vec<_> = (0..13).map(|at| (at, at + 1)).collect();
        wires.push((13, 0));
        arrange(ForceDirected, &mut ring, &wires);
        assert_apart(&ring);
        let mut loose = boxes(12, 100.0, 50.0);
        arrange(ForceDirected, &mut loose, &[]);
        assert_apart(&loose);
        assert!(
            extent(&loose) < 12.0 * 5000.0 * 6.0,
            "packed and not scattered"
        );
    }

    #[test]
    fn a_wire_pulls_its_ends_together() {
        let mut six = boxes(6, 80.0, 40.0);
        let options = LayoutOptions::default();
        force_directed(
            &mut six,
            &edges(&[(0, 1)]),
            &options,
            &mut Rng::from_seed(1),
        );
        let distance = |a: usize, b: usize| six[a].area().center().distance(six[b].area().center());
        let wired = distance(0, 1);
        for a in 0..6 {
            for b in a + 1..6 {
                assert!(distance(a, b) >= wired - 1e-3, "{a} and {b}");
            }
        }
    }

    #[test]
    fn parts_that_are_not_connected_stay_near_and_keep_their_shape() {
        assert_eq!(components(8, &edges(&TWO_CHAINS)), [0, 0, 0, 0, 1, 1, 1, 1]);
        assert_eq!(components(3, &edges(&[(2, 0)])), [0, 1, 0]);

        let mut apart = boxes(8, 100.0, 50.0);
        arrange(ForceDirected, &mut apart, &TWO_CHAINS);
        assert_apart(&apart);
        let mut joined = boxes(8, 100.0, 50.0);
        let mut wires = TWO_CHAINS.to_vec();
        wires.push((3, 4));
        arrange(ForceDirected, &mut joined, &wires);
        assert!(extent(&apart) < extent(&joined) * 2.0);

        // The first part is arranged with the same random numbers as it would be alone.
        let mut alone = boxes(4, 100.0, 50.0);
        arrange(ForceDirected, &mut alone, &TWO_CHAINS[..3]);
        let moved = apart[0].position - alone[0].position;
        for (together, alone) in apart.iter().zip(&alone) {
            assert!(together.position.distance(alone.position + moved) < 0.01);
        }
    }
}
