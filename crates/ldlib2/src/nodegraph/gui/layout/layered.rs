//! `LayeredLayout` — in columns along the flow, after Sugiyama, as Graphviz, ELK and dagre do it.
//!
//! 1. **Cycles are broken** by turning a wire around wherever the graph leads back to itself. That only
//!    counts here: the wire itself stays as it is.
//! 2. **Every node gets a column**, as far right as the longest way to it, and then as near to whoever
//!    reads from it as it can be. Without the second a constant is at the far left, with a wire across
//!    everything.
//! 3. **Each column is put in order**, so that few wires cross: by the median of the neighbours, back and
//!    forth, and by swapping two that are next to each other. The best order seen is kept. To find the
//!    best there is takes for ever.
//! 4. **Each column is moved** up and down to where its wires come out straight, port to port. With the
//!    order and the gaps given, there is one arrangement that is off by the least squares, and
//!    [`isotonic`] finds it.

use super::{LayoutBox, LayoutEdge, LayoutOptions};

/// How often a sweep of swaps is repeated at most.
const TRANSPOSE_PASSES: usize = 8;

/// `layout`. The edges are all between two different boxes that exist.
pub(super) fn arrange(boxes: &mut [LayoutBox], edges: &[LayoutEdge], options: &LayoutOptions) {
    let count = boxes.len();
    let edges = remove_cycles(count, edges);
    let layer_of = assign_layers(count, &edges);
    let layer_count = layer_of.iter().max().map_or(0, |last| last + 1);
    let mut layers = vec![Vec::new(); layer_count];
    // In the order they are in now, so that what is almost tidy stays as it is.
    let mut from_top: Vec<usize> = (0..count).collect();
    from_top.sort_by(|a, b| boxes[*a].position.y.total_cmp(&boxes[*b].position.y));
    for node in from_top {
        layers[layer_of[node]].push(node);
    }
    reduce_crossings(&mut layers, &edges, &layer_of, options.iterations.max(1));
    assign_flow(boxes, &layers, options.layer_spacing);
    let passes = options.iterations.max(2);
    assign_cross(boxes, &layers, &edges, options.node_spacing, passes);
}

/// `neighbours` — for each node where its wires lead, or with `forward` unset, where they come from.
fn neighbours(count: usize, edges: &[LayoutEdge], forward: bool) -> Vec<Vec<usize>> {
    let mut lists = vec![Vec::new(); count];
    for edge in edges {
        let (own, other) = if forward {
            (edge.from, edge.to)
        } else {
            (edge.to, edge.from)
        };
        lists[own].push(other);
    }
    lists
}

/// `removeCycles` — the same edges, with every one turned around that leads back to a node on the way to
/// it. Which those are depends on where one begins.
fn remove_cycles(count: usize, edges: &[LayoutEdge]) -> Vec<LayoutEdge> {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        New,
        OnPath,
        Done,
    }

    let mut outgoing = vec![Vec::new(); count];
    for (at, edge) in edges.iter().enumerate() {
        outgoing[edge.from].push(at);
    }
    let mut edges = edges.to_vec();
    let mut states = vec![State::New; count];
    for root in 0..count {
        if states[root] != State::New {
            continue;
        }
        states[root] = State::OnPath;
        // A node, and how many of its edges were followed.
        let mut path = vec![(root, 0)];
        while let Some((node, followed)) = path.last_mut() {
            let Some(at) = outgoing[*node].get(*followed).copied() else {
                states[*node] = State::Done;
                path.pop();
                continue;
            };
            *followed += 1;
            let edge = edges[at];
            match states[edge.to] {
                State::OnPath => {
                    edges[at] = LayoutEdge {
                        from: edge.to,
                        to: edge.from,
                        from_offset: edge.to_offset,
                        to_offset: edge.from_offset,
                    };
                }
                State::New => {
                    states[edge.to] = State::OnPath;
                    path.push((edge.to, 0));
                }
                State::Done => {}
            }
        }
    }
    edges
}

/// `assignLayers`. There are no cycles left.
fn assign_layers(count: usize, edges: &[LayoutEdge]) -> Vec<usize> {
    let successors = neighbours(count, edges, true);
    let mut waits_for: Vec<usize> = vec![0; count];
    for edge in edges {
        waits_for[edge.to] += 1;
    }
    let mut order: Vec<usize> = (0..count).filter(|node| waits_for[*node] == 0).collect();
    let mut layer_of = vec![0; count];
    let mut next = 0;
    while let Some(node) = order.get(next).copied() {
        next += 1;
        for successor in &successors[node] {
            layer_of[*successor] = layer_of[*successor].max(layer_of[node] + 1);
            waits_for[*successor] -= 1;
            if waits_for[*successor] == 0 {
                order.push(*successor);
            }
        }
    }
    for node in order.into_iter().rev() {
        let readers = successors[node].iter().map(|reader| layer_of[*reader]);
        if let Some(first) = readers.min() {
            layer_of[node] = layer_of[node].max(first - 1);
        }
    }
    layer_of
}

/// `reduceCrossings`.
fn reduce_crossings(
    layers: &mut [Vec<usize>],
    edges: &[LayoutEdge],
    layer_of: &[usize],
    iterations: usize,
) {
    let count = layer_of.len();
    let successors = neighbours(count, edges, true);
    let predecessors = neighbours(count, edges, false);
    let mut places = vec![0; count];
    update_places(layers, &mut places);
    let mut best = layers.to_vec();
    let mut fewest = count_crossings(edges, layer_of, &places);
    for _ in 0..iterations {
        if fewest == 0 {
            break;
        }
        for layer in layers.iter_mut().skip(1) {
            sort_by_median(layer, &predecessors, &places);
        }
        update_places(layers, &mut places);
        for layer in layers.iter_mut().rev().skip(1) {
            sort_by_median(layer, &successors, &places);
        }
        update_places(layers, &mut places);
        transpose(layers, &successors, &predecessors, &mut places);
        let crossings = count_crossings(edges, layer_of, &places);
        if crossings < fewest {
            fewest = crossings;
            best = layers.to_vec();
        }
    }
    layers.clone_from_slice(&best);
}

fn update_places(layers: &[Vec<usize>], places: &mut [usize]) {
    for (place, node) in layers.iter().flat_map(|layer| layer.iter().enumerate()) {
        places[*node] = place;
    }
}

/// `sortByMedian` — by the median place of each node's neighbours. One without any keeps its own, or it
/// would drift to an end.
fn sort_by_median(layer: &mut Vec<usize>, neighbours: &[Vec<usize>], places: &[usize]) {
    let median = |(own, node): (usize, usize)| {
        let mut found: Vec<_> = neighbours[node]
            .iter()
            .map(|other| places[*other])
            .collect();
        found.sort_unstable();
        let middle = found.len() / 2;
        let key = match found.len() {
            0 => own as f64,
            odd if odd % 2 == 1 => found[middle] as f64,
            _ => (found[middle - 1] + found[middle]) as f64 / 2.0,
        };
        (key, node)
    };
    let mut keyed: Vec<_> = layer.iter().copied().enumerate().map(median).collect();
    keyed.sort_by(|(a, _), (b, _)| a.total_cmp(b));
    *layer = keyed.into_iter().map(|(_, node)| node).collect();
}

/// `transpose` — swaps two that are next to each other wherever that saves a crossing.
fn transpose(
    layers: &mut [Vec<usize>],
    successors: &[Vec<usize>],
    predecessors: &[Vec<usize>],
    places: &mut [usize],
) {
    for _ in 0..TRANSPOSE_PASSES {
        let mut has_improved = false;
        for layer in layers.iter_mut() {
            for at in 1..layer.len() {
                let (upper, lower) = (layer[at - 1], layer[at]);
                let crossings = |upper: usize, lower: usize| {
                    let sides = [successors, predecessors];
                    let counts =
                        sides.map(|side| pair_crossings(&side[upper], &side[lower], places));
                    counts[0] + counts[1]
                };
                if crossings(lower, upper) < crossings(upper, lower) {
                    layer.swap(at - 1, at);
                    has_improved = true;
                }
            }
        }
        update_places(layers, places);
        if !has_improved {
            return;
        }
    }
}

/// `pairCrossings` — between the wires of two nodes, when the first is above the second.
fn pair_crossings(upper: &[usize], lower: &[usize], places: &[usize]) -> usize {
    let below = |a: &usize| lower.iter().filter(|b| places[*a] > places[**b]).count();
    upper.iter().map(below).sum()
}

/// `countCrossings` — between each column and the next. A wire that passes a column over is not counted.
fn count_crossings(edges: &[LayoutEdge], layer_of: &[usize], places: &[usize]) -> usize {
    let is_short = |edge: &&LayoutEdge| layer_of[edge.to] == layer_of[edge.from] + 1;
    let short: Vec<_> = edges.iter().filter(is_short).collect();
    let crosses = |a: &LayoutEdge, b: &LayoutEdge| {
        layer_of[a.from] == layer_of[b.from]
            && places[a.from] != places[b.from]
            && places[a.to] != places[b.to]
            && (places[a.from] < places[b.from]) != (places[a.to] < places[b.to])
    };
    let after = |(at, a): (usize, &&LayoutEdge)| {
        let others = short[at + 1..].iter();
        others.filter(|b| crosses(a, b)).count()
    };
    short.iter().enumerate().map(after).sum()
}

/// `assignFlow` — each column is as wide as its widest node.
fn assign_flow(boxes: &mut [LayoutBox], layers: &[Vec<usize>], spacing: f32) {
    let mut left = 0.0;
    for layer in layers {
        let mut width = 0.0_f32;
        for node in layer {
            boxes[*node].position.x = left;
            width = width.max(boxes[*node].size.x);
        }
        left += width + spacing;
    }
}

/// `assignCross`.
fn assign_cross(
    boxes: &mut [LayoutBox],
    layers: &[Vec<usize>],
    edges: &[LayoutEdge],
    spacing: f32,
    passes: usize,
) {
    for layer in layers {
        let mut top = 0.0;
        for node in layer {
            boxes[*node].position.y = top;
            top += boxes[*node].size.y + spacing;
        }
    }
    for pass in 0..passes {
        let from_left = pass % 2 == 0;
        let relax = |layer: &Vec<usize>| relax_layer(boxes, layer, edges, from_left, spacing);
        if from_left {
            layers.iter().skip(1).for_each(relax);
        } else {
            layers.iter().rev().skip(1).for_each(relax);
        }
    }
}

/// `relaxLayer` — moves the nodes of one column to where their wires to the column before, or after, want
/// them.
fn relax_layer(
    boxes: &mut [LayoutBox],
    layer: &[usize],
    edges: &[LayoutEdge],
    from_left: bool,
    spacing: f32,
) {
    let wish = |node: &usize| {
        let own = boxes[*node];
        let middle = |offset: Option<f32>, one: LayoutBox| offset.unwrap_or(one.size.y / 2.0);
        let wishes = edges.iter().filter_map(|edge| {
            let (at, own_offset, other, other_offset) = if from_left {
                (edge.to, edge.to_offset, edge.from, edge.from_offset)
            } else {
                (edge.from, edge.from_offset, edge.to, edge.to_offset)
            };
            let other = boxes[other];
            let port = other.position.y + middle(other_offset, other);
            (at == *node).then(|| port - middle(own_offset, own))
        });
        let wishes: Vec<f32> = wishes.collect();
        if wishes.is_empty() {
            own.position.y
        } else {
            wishes.iter().sum::<f32>() / wishes.len() as f32
        }
    };
    let desired: Vec<_> = layer.iter().map(wish).collect();
    let gap = |node: &usize| boxes[*node].size.y + spacing;
    let gaps: Vec<_> = layer.iter().map(gap).collect();
    for (node, top) in layer.iter().zip(isotonic(&desired, &gaps)) {
        boxes[*node].position.y = top;
    }
}

/// `isotonic` — the numbers nearest to `desired`, by the sum of the squares, of which each is at least
/// its gap more than the one before.
///
/// Whoever fits where it wants to be is there. Those that would collide become a block, which is where
/// they want to be on average.
fn isotonic(desired: &[f32], gaps: &[f32]) -> Vec<f32> {
    // Less the gaps before it, each only has to be no less than the one before.
    let offsets = gaps.iter().scan(0.0, |next, gap| {
        let offset = *next;
        *next += gap;
        Some(offset)
    });
    let offsets: Vec<f32> = offsets.collect();
    let mut blocks: Vec<(f64, usize)> = Vec::new();
    for (wish, offset) in desired.iter().zip(&offsets) {
        let mut block = (f64::from(wish - offset), 1);
        while let Some((value, weight)) = blocks.pop_if(|(value, _)| *value > block.0) {
            let total = weight + block.1;
            let sum = value * weight as f64 + block.0 * block.1 as f64;
            block = (sum / total as f64, total);
        }
        blocks.push(block);
    }
    let values = blocks
        .into_iter()
        .flat_map(|(value, weight)| std::iter::repeat_n(value, weight));
    let placed = values.zip(offsets);
    placed
        .map(|(value, offset)| value as f32 + offset)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{assert_apart, boxes, edges, placed};
    use super::super::{GraphLayoutAlgorithm, LayoutDirection};
    use super::*;
    use crate::utils::rng::Rng;

    fn arranged(mut boxes: Vec<LayoutBox>, pairs: &[(usize, usize)]) -> Vec<LayoutBox> {
        super::super::fixture::arrange(GraphLayoutAlgorithm::Layered, &mut boxes, pairs);
        assert_apart(&boxes);
        boxes
    }

    fn layers(count: usize, pairs: &[(usize, usize)]) -> Vec<usize> {
        assign_layers(count, &remove_cycles(count, &edges(pairs)))
    }

    fn middle(one: &LayoutBox) -> f32 {
        one.area().center().y
    }

    #[test]
    fn a_node_is_right_before_whoever_reads_from_it() {
        assert_eq!(layers(3, &[(0, 1), (1, 2)]), [0, 1, 2]);
        assert_eq!(layers(4, &[(0, 1), (0, 2), (1, 3), (2, 3)]), [0, 1, 1, 2]);
        // 4 could be in the first column, and is next to 3.
        let late = layers(5, &[(0, 1), (1, 2), (2, 3), (4, 3)]);
        assert_eq!(late, [0, 1, 2, 3, 2]);
        // The end of a short chain is not at the end of the long one.
        assert_eq!(layers(5, &[(0, 1), (1, 2), (3, 4)]), [0, 1, 2, 0, 1]);
    }

    #[test]
    fn a_cycle_is_broken_by_turning_one_wire() {
        let ring = edges(&[(0, 1), (1, 2), (2, 0)]);
        let broken = remove_cycles(3, &ring);
        assert_eq!(broken, edges(&[(0, 1), (1, 2), (0, 2)]));
        assert_eq!(layers(3, &[(0, 1), (1, 2), (2, 0)]), [0, 1, 2]);
        assert_eq!(layers(2, &[(0, 1), (1, 0)]), [0, 1], "there and back");
        arranged(
            boxes(6, 100.0, 40.0),
            &[(0, 1), (1, 2), (2, 3), (3, 1), (3, 4), (4, 5), (5, 0)],
        );
    }

    #[test]
    fn those_that_collide_share_the_way() {
        let wide = [50.0; 3];
        assert_eq!(isotonic(&[0.0, 100.0, 250.0], &wide), [0.0, 100.0, 250.0]);
        assert_eq!(isotonic(&[0.0, 0.0], &wide[..2]), [-25.0, 25.0]);
        assert_eq!(isotonic(&[7.0], &[50.0]), [7.0]);
        assert!(isotonic(&[], &[]).is_empty());
        let placed = isotonic(&[300.0, 10.0, 200.0, 0.0, 5.0], &[40.0; 5]);
        assert!(placed.windows(2).all(|two| two[1] >= two[0] + 40.0 - 1e-3));
    }

    #[test]
    fn a_chain_is_a_straight_line() {
        let chain = arranged(boxes(5, 120.0, 50.0), &[(0, 1), (1, 2), (2, 3), (3, 4)]);
        for (at, one) in chain.iter().enumerate() {
            assert_eq!(one.position.x, at as f32 * 200.0);
            assert_eq!(one.position.y, chain[0].position.y);
        }

        let mut down = boxes(3, 120.0, 50.0);
        let options = LayoutOptions {
            direction: LayoutDirection::TopBottom,
            ..LayoutOptions::default()
        };
        let wires = edges(&[(0, 1), (1, 2)]);
        GraphLayoutAlgorithm::Layered.arrange(&mut down, &wires, &options, &mut Rng::default());
        assert_eq!(down[2].position.y, 2.0 * 130.0);
        assert_eq!(down[2].position.x, down[0].position.x);
    }

    #[test]
    fn it_is_the_ports_that_are_level() {
        let mut two = vec![
            placed(100.0, 40.0, 0.0, 0.0),
            placed(100.0, 200.0, 0.0, 0.0),
        ];
        let edge = LayoutEdge {
            from_offset: Some(20.0),
            to_offset: Some(90.0),
            ..LayoutEdge::new(0, 1)
        };
        arrange(&mut two, &[edge], &LayoutOptions::default());
        assert_eq!(two[0].position.y + 20.0, two[1].position.y + 90.0);

        let fan = arranged(boxes(4, 100.0, 40.0), &[(0, 3), (1, 3), (2, 3)]);
        let average = fan[..3].iter().map(middle).sum::<f32>() / 3.0;
        assert!((middle(&fan[3]) - average).abs() < 1.0);
    }

    #[test]
    fn wires_that_cross_are_untangled() {
        let crossed = vec![
            placed(100.0, 40.0, 0.0, 0.0),
            placed(100.0, 40.0, 0.0, 100.0),
            placed(100.0, 40.0, 200.0, 0.0),
            placed(100.0, 40.0, 200.0, 100.0),
        ];
        let four = arranged(crossed, &[(0, 3), (1, 2)]);
        let is_above = |a: usize, b: usize| four[a].position.y < four[b].position.y;
        assert_eq!(is_above(0, 1), is_above(3, 2));
    }

    #[test]
    fn a_tangle_of_all_sizes_does_not_overlap() {
        let sizes = (0..12).map(|i| {
            let size = (60 + i % 4 * 70, 30 + i % 5 * 60);
            placed(
                size.0 as f32,
                size.1 as f32,
                i as f32 * 13.0,
                i as f32 * 7.0,
            )
        });
        let wires = [
            (0, 4),
            (1, 4),
            (2, 5),
            (3, 5),
            (4, 6),
            (5, 6),
            (6, 7),
            (7, 8),
            (8, 9),
            (2, 9),
            (10, 11),
            (11, 6),
        ];
        let sizes: Vec<_> = sizes.collect();
        let first = arranged(sizes.clone(), &wires);
        assert_eq!(arranged(sizes, &wires), first, "the same every time");
        arranged(boxes(6, 90.0, 40.0), &[]);
    }
}
