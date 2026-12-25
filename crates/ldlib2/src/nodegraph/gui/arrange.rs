//! `LayoutCommands.AutoLayoutCommand` — what [`layout`](super::layout) is given for a graph, and what is
//! done with the answer.
//!
//! What is moved depends on what is selected, as in Java. A placemat that is selected is one box, and
//! what is on it rides along. Nodes on one that is not are arranged by themselves, inside of it, and it
//! grows if they no longer fit. It never shrinks: it is also a name for an area somebody drew. With
//! nothing selected, everything is arranged, and placemats are boxes.
//!
//! **Deviations.**
//!
//! - A node on two placemats, one on the other, moves with the first of them. In Java it moves with both,
//!   and ends up on neither.
//! - A reroute point that several wires share goes as far as they do on average. In Java it goes along
//!   with each of them in turn.

use std::collections::{HashMap, HashSet};

use glam::Vec2;
use uuid::Uuid;

use super::area::Area;
use super::layout::{GraphLayoutAlgorithm, LayoutBox, LayoutDirection, LayoutEdge, LayoutOptions};
use super::scene::{Measures, PLACEMAT_TITLE_HEIGHT, Scene};
use super::snap::round_to;
use super::wire::WireRouteStyle;
use crate::nodegraph::element::Capabilities;
use crate::nodegraph::graph::GraphModel;
use crate::nodegraph::port::{PortKey, PortOrientation};
use crate::utils::rng::Rng;

/// `PLACEMAT_PADDING` — from the edge of a placemat that grew to the nodes on it.
const PLACEMAT_PADDING: f32 = 20.0;
/// `FALLBACK_NODE_SIZE` — for one that has not been laid out.
const FALLBACK_NODE_SIZE: Vec2 = Vec2::new(150.0, 60.0);
/// `LayoutOptions.seed`. Always the same, so that the same graph always comes out the same.
const SEED: u64 = 0x5EED;

/// `Unit` — something that moves as one.
struct Unit {
    /// The placemat, for one with what is on it.
    mat: Option<Uuid>,
    /// `nodes` — whose wires are the unit's.
    nodes: Vec<Uuid>,
    area: Area,
}

/// The node that a port's wires count for. A block is part of its context.
fn owner(graph: &GraphModel, port: &PortKey) -> Uuid {
    let node = graph.node(port.node);
    let context = node.and_then(|node| node.kind.context());
    context.unwrap_or(port.node)
}

/// `execute`. With less than two things to arrange it does nothing.
pub(super) fn auto_layout(
    graph: &mut GraphModel,
    measures: &Measures,
    selection: &[Uuid],
    algorithm: GraphLayoutAlgorithm,
    grid: Option<f32>,
) {
    let grid = grid.filter(|size| *size > 0.0);
    // Who is on what is a question of where they are, so it is asked before anything moves.
    let size_of = |uid: Uuid| {
        let measured = measures
            .size(uid)
            .filter(|size| size.cmpgt(Vec2::ZERO).all());
        measured.unwrap_or(FALLBACK_NODE_SIZE)
    };
    let mats = graph.placemats().map(|mat| mat.uid);
    let on_mats: Vec<(Uuid, Vec<Uuid>)> = mats
        .map(|mat| (mat, graph.contained_nodes(mat, &|uid| Some(size_of(uid)))))
        .collect();
    let units = collect_units(graph, selection, &on_mats, &size_of);
    if units.len() < 2 {
        return;
    }
    let unit_of: HashMap<Uuid, usize> = units
        .iter()
        .enumerate()
        .flat_map(|(at, unit)| unit.nodes.iter().map(move |node| (*node, at)))
        .collect();

    let scene = Scene::new(graph, measures, WireRouteStyle::Straight);
    let direction = detect_direction(graph, &unit_of);
    let axis = usize::from(direction == LayoutDirection::LeftRight);
    let edges: Vec<_> = graph
        .wires()
        .filter_map(|wire| {
            let end = |port: &PortKey| {
                let unit = *unit_of.get(&owner(graph, port))?;
                let position = scene.port_position(port);
                let offset = position.map(|at| at[axis] - units[unit].area.min[axis]);
                Some((unit, offset))
            };
            let ((from, from_offset), (to, to_offset)) = (end(&wire.from)?, end(&wire.to)?);
            Some(LayoutEdge {
                from,
                to,
                from_offset,
                to_offset,
            })
        })
        .collect();
    let mut boxes: Vec<_> = units
        .iter()
        .map(|unit| LayoutBox {
            size: unit.area.size(),
            position: unit.area.min,
        })
        .collect();
    let corner = |boxes: &[LayoutBox]| {
        let corners = boxes.iter().map(|one| one.position);
        corners.reduce(Vec2::min).unwrap_or_default()
    };
    let before = corner(&boxes);
    let options = LayoutOptions {
        direction,
        layer_spacing: if axis == 1 { 96.0 } else { 72.0 },
        node_spacing: grid.map_or(32.0, |size| (size * 2.0).max(16.0)),
        ..LayoutOptions::default()
    };
    algorithm.arrange(&mut boxes, &edges, &options, &mut Rng::from_seed(SEED));

    // Where it was, so that it does not jump away, or in the corner of the placemat it is on.
    let host = sole_host(&units, &on_mats);
    let title = Vec2::new(0.0, PLACEMAT_TITLE_HEIGHT);
    let inside = host.and_then(|(mat, _)| graph.position(mat));
    let anchor = inside.map_or(before, |corner| corner + PLACEMAT_PADDING + title);
    let shift = anchor - corner(&boxes);
    let mut moved = HashMap::new();
    for (unit, target) in units.iter().zip(&boxes) {
        let target = target.position + shift;
        let target = grid.map_or(target, |size| target.map(|at| round_to(at, size)));
        let by = target - unit.area.min;
        if let Some(mat) = unit.mat {
            graph.move_by(mat, by);
        }
        for node in &unit.nodes {
            graph.move_by(*node, by);
            moved.insert(*node, by);
        }
    }
    move_reroute_points(graph, &moved);
    if let Some((mat, nodes)) = host {
        grow(graph, mat, nodes, &size_of);
    }
}

/// `collectUnits`. What is at infinity stays there, and does not draw the others to it.
fn collect_units(
    graph: &GraphModel,
    selection: &[Uuid],
    on_mats: &[(Uuid, Vec<Uuid>)],
    size_of: &dyn Fn(Uuid) -> Vec2,
) -> Vec<Unit> {
    let is_chosen = |uid: Uuid| {
        (selection.is_empty() || selection.contains(&uid))
            && graph.capabilities(uid).has(Capabilities::MOVABLE)
    };
    let mut claimed = HashSet::new();
    let mut units = Vec::new();
    for mat in graph.placemats().filter(|mat| is_chosen(mat.uid)) {
        let on_it = on_mats.iter().find(|(other, _)| *other == mat.uid);
        let on_it = on_it.into_iter().flat_map(|(_, nodes)| nodes).copied();
        units.push(Unit {
            mat: Some(mat.uid),
            nodes: on_it.filter(|node| claimed.insert(*node)).collect(),
            area: Area::new(mat.position, mat.size),
        });
    }
    for node in graph.nodes().filter(|node| is_chosen(node.uid)) {
        if !claimed.contains(&node.uid) {
            units.push(Unit {
                mat: None,
                nodes: vec![node.uid],
                area: Area::new(node.settings.position, size_of(node.uid)),
            });
        }
    }
    units.retain(|unit| unit.area.min.is_finite() && unit.area.max.is_finite());
    units
}

/// `detectDirection` — whichever way more of the ports face that are connected here.
fn detect_direction(graph: &GraphModel, unit_of: &HashMap<Uuid, usize>) -> LayoutDirection {
    let is_inside = |port: &PortKey| unit_of.contains_key(&owner(graph, port));
    let wires = graph.wires();
    let inside = wires.filter(|wire| is_inside(&wire.from) && is_inside(&wire.to));
    let ports = inside.flat_map(|wire| [&wire.from, &wire.to]);
    let ports = ports.filter_map(|port| graph.port(port));
    let downward = ports.map(|port| match port.orientation {
        PortOrientation::Vertical => 1,
        PortOrientation::Horizontal => -1,
    });
    if downward.sum::<i32>() > 0 {
        LayoutDirection::TopBottom
    } else {
        LayoutDirection::LeftRight
    }
}

/// `soleHostPlacemat` — the smallest placemat that every node is on, when no placemat is among what is
/// arranged.
fn sole_host<'a>(units: &[Unit], on_mats: &'a [(Uuid, Vec<Uuid>)]) -> Option<(Uuid, &'a [Uuid])> {
    if units.iter().any(|unit| unit.mat.is_some()) {
        return None;
    }
    let holds_all = |nodes: &[Uuid]| {
        let mut arranged = units.iter().flat_map(|unit| &unit.nodes);
        arranged.all(|node| nodes.contains(node))
    };
    let hosts = on_mats.iter().filter(|(_, nodes)| holds_all(nodes));
    let host = hosts.min_by_key(|(_, nodes)| nodes.len())?;
    Some((host.0, &host.1))
}

/// `nudgeReroutePoints` — moves each point by half of what the two nodes of its wire moved. That is
/// rough, but left where it is it would pull the wire back across the canvas.
fn move_reroute_points(graph: &mut GraphModel, moved: &HashMap<Uuid, Vec2>) {
    let mut ways: HashMap<Uuid, Vec<Vec2>> = HashMap::new();
    for wire in graph.wires() {
        let by = |port: &PortKey| moved.get(&owner(graph, port));
        if let (Some(from), Some(to)) = (by(&wire.from), by(&wire.to)) {
            for point in graph.reroute_chain(wire.route_via) {
                ways.entry(point).or_default().push(from.midpoint(*to));
            }
        }
    }
    for (point, ways) in ways {
        graph.move_by(point, ways.iter().sum::<Vec2>() / ways.len() as f32);
    }
}

/// `growPlacemat`. Only the host: one that lost a node to a layout does not run after it.
fn grow(graph: &mut GraphModel, mat: Uuid, nodes: &[Uuid], size_of: &dyn Fn(Uuid) -> Vec2) {
    let boxes = nodes.iter().filter_map(|node| {
        let area = Area::new(graph.position(*node)?, size_of(*node)).grown(PLACEMAT_PADDING);
        let min = area.min - Vec2::new(0.0, PLACEMAT_TITLE_HEIGHT);
        Some(Area { min, ..area })
    });
    let Some(needed) = boxes.reduce(Area::union) else {
        return;
    };
    graph.edit_placemat(mat, |mat| {
        let area = Area::new(mat.position, mat.size).union(needed);
        (mat.position, mat.size) = (area.min, area.size());
    });
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{graph, input, measure, node, output, pair};
    use super::GraphLayoutAlgorithm::{Grid, Layered};
    use super::*;

    fn arrange(graph: &mut GraphModel, selection: &[Uuid], grid: Option<f32>) {
        let measures = measure(graph);
        auto_layout(graph, &measures, selection, Layered, grid);
    }

    fn places<const N: usize>(graph: &GraphModel, nodes: [Uuid; N]) -> [Vec2; N] {
        nodes.map(|uid| graph.position(uid).unwrap())
    }

    #[test]
    fn a_chain_comes_out_with_level_ports_where_it_was() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        let third = node(&mut graph, "Add", 40.0, 300.0);
        graph.create_wire(&output(second, "out"), &input(third, "b"));
        arrange(&mut graph, &[], None);
        // `b` is one row further down than `out`.
        let [a, b, c] = places(&graph, [first, second, third]);
        assert_eq!([a.x, b.x, c.x], [0.0, 196.0, 392.0]);
        assert_eq!((b.y - a.y, c.y - b.y), (0.0, -10.0));
        assert_eq!(c.y, 0.0, "the corner is where it was");

        arrange(&mut graph, &[], Some(16.0));
        for place in places(&graph, [first, second, third]) {
            assert_eq!(place % 16.0, Vec2::ZERO);
        }
    }

    #[test]
    fn a_graph_with_ports_above_and_below_flows_down() {
        let mut graph = graph();
        let (first, second) = (
            node(&mut graph, "Step", 0.0, 0.0),
            node(&mut graph, "Step", 300.0, 0.0),
        );
        graph.create_wire(&output(first, "then"), &input(second, "in"));
        arrange(&mut graph, &[], None);
        let [a, b] = places(&graph, [first, second]);
        assert_eq!(b.y - a.y, 50.0 + 72.0);
    }

    #[test]
    fn only_what_is_selected_moves_and_one_alone_does_not() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        let bystander = node(&mut graph, "Add", 7.0, 7.0);
        arrange(&mut graph, &[second], None);
        assert_eq!(graph.position(second), Some(Vec2::new(300.0, 0.0)));
        arrange(&mut graph, &[first, second], None);
        assert_eq!(graph.position(second), Some(Vec2::new(196.0, 0.0)));
        assert_eq!(graph.position(bystander), Some(Vec2::splat(7.0)));
    }

    #[test]
    fn a_selected_placemat_takes_along_what_is_on_it() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        let rider = node(&mut graph, "Add", 330.0, 60.0);
        // Two of them, both under the same two nodes.
        let mats = [-20.0, -10.0].map(|by| {
            let corner = Vec2::new(300.0 + by, by);
            graph.create_placemat("Mat", corner, Vec2::splat(200.0))
        });
        let before = places(&graph, [second, rider]);
        let measures = measure(&graph);
        auto_layout(&mut graph, &measures, &[first, mats[0]], Grid, None);
        let after = places(&graph, [second, rider]);
        assert_ne!(after, before);
        assert_eq!(after[1] - after[0], before[1] - before[0]);
        let [mat] = places(&graph, [mats[0]]);
        assert_eq!(after[0] - mat, Vec2::splat(20.0));

        // Both mats at once, and still each node moves once.
        auto_layout(&mut graph, &measures, &[], Grid, None);
        let [corner, second] = places(&graph, [mats[0], second]);
        assert_eq!(second - corner, Vec2::splat(20.0));
    }

    #[test]
    fn a_placemat_grows_around_what_is_arranged_on_it() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        for (uid, x) in [(first, 20.0), (second, 30.0)] {
            graph.set_position(uid, Vec2::new(x, 50.0));
        }
        let mat = graph.create_placemat("Mat", Vec2::ZERO, Vec2::new(150.0, 300.0));
        arrange(&mut graph, &[first, second], None);
        let [a, b] = places(&graph, [first, second]);
        assert_eq!((a, b), (Vec2::new(20.0, 49.0), Vec2::new(216.0, 49.0)));
        let mat = graph.placemats().find(|other| other.uid == mat).unwrap();
        assert_eq!(mat.position, Vec2::ZERO);
        assert_eq!(mat.size, Vec2::new(336.0, 300.0), "wider, and no lower");
    }

    #[test]
    fn a_reroute_point_stays_between_its_nodes() {
        let mut graph = graph();
        let [_, second, wire] = pair(&mut graph);
        graph.set_position(second, Vec2::new(1000.0, 0.0));
        let point = graph
            .insert_reroute_point(wire, 0, Vec2::new(500.0, 40.0))
            .unwrap();
        // Another branch of it, to the same node.
        let branch = graph.create_wire(
            &output(graph.wire(wire).unwrap().from.node, "out"),
            &input(second, "b"),
        );
        graph.set_route(branch.unwrap(), Some(point));
        arrange(&mut graph, &[], None);
        let [node, point] = places(&graph, [second, point]);
        assert_eq!(point.x - 500.0, (node.x - 1000.0) / 2.0);
    }
}
