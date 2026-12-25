//! `GraphWireReroutePointTest` — reroute points are shared by wires like the end of a portal, and yet nobody
//! who asks what is connected to what can tell that there are any.

use glam::Vec2;
use ldlib2::nodegraph::*;
use uuid::Uuid;

use crate::nodes::*;

/// `fannedOutGraph` — a producer and two consumers, whose wires go through one point.
struct FannedOut {
    graph: GraphModel,
    trunk: Uuid,
    /// The first bent the wire, the second was drawn through the point.
    wires: [Uuid; 2],
    out: PortKey,
    ends: [PortKey; 2],
}

fn fanned_out() -> FannedOut {
    let mut graph = graph();
    let producer = node(&mut graph, "test_add", 0.0, 0.0);
    let first = node(&mut graph, "test_add", 400.0, 0.0);
    let second = node(&mut graph, "test_add", 400.0, 200.0);
    let a = wire(&mut graph, producer, first, "in1");
    let trunk = graph
        .insert_reroute_point(a, 0, Vec2::new(200.0, 0.0))
        .unwrap();
    let b = wire(&mut graph, producer, second, "in1");
    assert!(graph.set_route(b, Some(trunk)));
    FannedOut {
        graph,
        trunk,
        wires: [a, b],
        out: PortKey::output(producer, "out"),
        ends: [first, second].map(|node| PortKey::input(node, "in1")),
    }
}

fn point_count(graph: &GraphModel) -> usize {
    graph.reroute_points().count()
}

fn was_deleted(graph: &GraphModel, uid: Uuid) -> bool {
    let deleted = &graph.changes().deleted_models;
    graph.element(uid).is_none() && deleted.contains(&ElementId::Model(uid))
}

/// `reroutePointsDoNotChangeConnectionApi`.
#[test]
fn nothing_that_is_connected_changes_when_a_wire_bends() {
    let mut graph = graph();
    let producer = node(&mut graph, "test_add", 0.0, 0.0);
    let consumer = node(&mut graph, "test_add", 300.0, 0.0);
    let wire = wire(&mut graph, producer, consumer, "in1");
    let first = graph.insert_reroute_point(wire, 0, Vec2::new(100.0, 60.0));
    let second = graph.insert_reroute_point(wire, 1, Vec2::new(200.0, 60.0));

    let points = [first.unwrap(), second.unwrap()];
    assert_eq!(graph.wire_reroute_points(wire), points);
    let (out, end) = (
        PortKey::output(producer, "out"),
        PortKey::input(consumer, "in1"),
    );
    let model = graph.wire(wire).unwrap();
    assert_eq!((&model.from, &model.to), (&out, &end));
    assert_eq!((graph.nodes().count(), graph.wires().count()), (2, 1));
    assert_eq!(graph.wires_for_port(&out), [wire]);
    assert_eq!(graph.wires_for_port(&end), [wire]);
    assert_eq!(graph.connected_ports(&out), [&end]);
    assert_eq!(graph.connected_ports(&end), [&out]);
    for point in points {
        assert!(graph.reroute_point(point).is_some());
        assert_eq!(graph.reroute_source(point), Some(&out));
    }
}

/// `fanOutFromReroutePointSharesTheTrunk`.
#[test]
fn two_wires_go_through_one_point() {
    let FannedOut {
        graph,
        trunk,
        wires: [a, b],
        out,
        ends,
    } = fanned_out();
    assert_eq!(point_count(&graph), 1);
    assert_eq!(graph.wires_through(trunk).len(), 2);
    assert_eq!(graph.wire_reroute_points(a), [trunk]);
    assert_eq!(graph.wire_reroute_points(b), [trunk]);

    // Seen from its port, it is an output with two wires.
    assert_eq!(graph.wires().count(), 2);
    assert_eq!(graph.wires_for_port(&out).len(), 2);
    for (wire, end) in [a, b].into_iter().zip(&ends) {
        let wire = graph.wire(wire).unwrap();
        assert_eq!((&wire.from, &wire.to), (&out, end));
        assert!(graph.connected_ports(&out).contains(&end));
    }
    assert_eq!(graph.nodes().count(), 3, "a reroute point is no node");
}

/// `bendingASharedTrunkBendsEveryBranch`.
#[test]
fn a_bend_before_the_point_is_shared_and_one_after_it_is_not() {
    let FannedOut {
        mut graph,
        trunk,
        wires: [a, b],
        ..
    } = fanned_out();
    let upstream = graph.insert_reroute_point(a, 0, Vec2::new(100.0, 100.0));
    let upstream = upstream.unwrap();
    assert_eq!(point_count(&graph), 2);
    assert_eq!(graph.reroute_point(upstream).unwrap().upstream, None);
    assert_eq!(graph.reroute_point(trunk).unwrap().upstream, Some(upstream));
    for wire in [a, b] {
        assert_eq!(graph.wire_reroute_points(wire), [upstream, trunk]);
    }

    let tail = graph.insert_reroute_point(a, 2, Vec2::new(300.0, 100.0));
    assert_eq!(
        graph.wire_reroute_points(a),
        [upstream, trunk, tail.unwrap()]
    );
    assert_eq!(graph.wire_reroute_points(b), [upstream, trunk]);
}

/// `deletingASharedReroutePointKeepsEveryBranch`.
#[test]
fn a_shared_point_is_deleted_and_the_wires_are_not() {
    let FannedOut {
        mut graph,
        trunk,
        wires,
        out,
        ends,
    } = fanned_out();
    graph.delete_elements(&[trunk]);
    assert_eq!((graph.wires().count(), point_count(&graph)), (2, 0));
    assert_eq!(graph.wires_for_port(&out).len(), 2);
    for (wire, end) in wires.into_iter().zip(&ends) {
        let model = graph.wire(wire).unwrap();
        assert_eq!((&model.from, &model.to), (&out, end));
        assert!(graph.wire_reroute_points(wire).is_empty());
    }
    assert!(was_deleted(&graph, trunk));
}

/// `reroutePointOutlivesOneBranchButNotAll`.
#[test]
fn a_point_goes_with_the_last_wire_through_it() {
    let FannedOut {
        mut graph,
        trunk,
        wires: [a, b],
        ..
    } = fanned_out();
    graph.delete_elements(&[a]);
    assert_eq!(point_count(&graph), 1);
    assert!(graph.reroute_point(trunk).is_some());
    graph.delete_elements(&[b]);
    assert_eq!(point_count(&graph), 0);
    assert!(was_deleted(&graph, trunk));
}

/// `fanOutSurvivesSerialization`.
#[test]
fn what_is_shared_is_still_shared_when_it_is_loaded() {
    let FannedOut {
        mut graph,
        trunk,
        wires: [a, b],
        out,
        ends,
    } = fanned_out();
    let bend = Vec2::new(111.0, 222.0);
    let upstream = graph.insert_reroute_point(a, 0, bend).unwrap();

    let loaded = reload(&graph);
    assert_eq!(point_count(&loaded), 2);
    assert_eq!(loaded.reroute_point(upstream).unwrap().position, bend);
    assert_eq!(
        loaded.reroute_point(trunk).unwrap().upstream,
        Some(upstream)
    );
    assert_eq!(loaded.wires_through(trunk).len(), 2);
    for (wire, end) in [a, b].into_iter().zip(&ends) {
        assert_eq!(loaded.wire_reroute_points(wire), [upstream, trunk]);
        let wire = loaded.wire(wire).unwrap();
        assert_eq!((&wire.from, &wire.to), (&out, end));
        assert_eq!(wire.route_via, Some(trunk));
    }
}

/// `fanOutSurvivesCopyPaste`.
#[test]
fn what_is_shared_is_still_shared_when_it_is_pasted() {
    let FannedOut {
        mut graph, trunk, ..
    } = fanned_out();
    let nodes: Vec<_> = graph.nodes().map(|node| node.uid).collect();
    let copied = graph.copy_elements(&nodes);
    let offset = Vec2::new(40.0, 20.0);
    graph.paste_elements(&copied, offset, &|_| true);

    assert_eq!(point_count(&graph), 2);
    let original = graph.reroute_point(trunk).unwrap().position;
    let pasted = graph.reroute_points().find(|point| point.uid != trunk);
    let pasted = pasted.unwrap();
    assert_eq!(pasted.position, original + offset);
    assert_eq!(graph.wires_through(pasted.uid).len(), 2);
    assert_eq!(graph.wires_through(trunk).len(), 2);
}

/// `reSourcingAReroutePointMovesEveryBranch`.
#[test]
fn a_point_is_taken_to_another_output_with_all_its_wires() {
    let FannedOut {
        mut graph,
        trunk,
        wires,
        out,
        ends,
    } = fanned_out();
    let producer = node(&mut graph, "test_add", 0.0, 400.0);
    let source = PortKey::output(producer, "out");
    assert!(graph.set_reroute_source(trunk, &source));

    assert_eq!(graph.wires().count(), 2);
    assert_eq!(graph.wires_for_port(&source).len(), 2);
    assert!(graph.wires_for_port(&out).is_empty());
    for (wire, end) in wires.into_iter().zip(&ends) {
        assert_eq!(graph.wire_reroute_points(wire), [trunk]);
        let wire = graph.wire(wire).unwrap();
        assert_eq!((&wire.from, &wire.to), (&source, end));
    }
    assert_eq!(graph.reroute_source(trunk), Some(&source));
}

/// `reSourcingDetachesTheOldUpstream`.
#[test]
fn a_point_that_is_taken_away_leaves_those_before_it() {
    let FannedOut {
        mut graph,
        trunk,
        wires: [a, b],
        ..
    } = fanned_out();
    let upstream = graph.insert_reroute_point(a, 0, Vec2::new(100.0, 0.0));
    let upstream = upstream.unwrap();
    assert_eq!(graph.reroute_point(trunk).unwrap().upstream, Some(upstream));
    let producer = node(&mut graph, "test_add", 0.0, 400.0);
    assert!(graph.set_reroute_source(trunk, &PortKey::output(producer, "out")));

    assert_eq!(graph.reroute_point(trunk).unwrap().upstream, None);
    for wire in [a, b] {
        assert_eq!(graph.wire_reroute_points(wire), [trunk]);
    }
    assert_eq!(point_count(&graph), 1, "the other one led nowhere else");
}

/// `reroutePointCentreRoundTrips`.
#[test]
fn a_point_is_half_a_dot_away_from_its_corner() {
    let mut graph = graph();
    let center = Vec2::new(120.0, 80.0);
    let corner = WireReroutePointModel::center_to_position(center);
    let point = graph.create_reroute_point(corner, None);
    assert_eq!(graph.reroute_point(point).unwrap().center(), center);

    let center = Vec2::new(200.0, 30.0);
    assert!(graph.set_position(point, WireReroutePointModel::center_to_position(center)));
    let point = graph.reroute_point(point).unwrap();
    assert_eq!(point.position, center - WireReroutePointModel::SIZE / 2.0);
    assert_eq!(point.center(), center);
    let (input, output) = (point.input_anchor(), point.output_anchor());
    assert!(input.x < center.x && output.x > center.x);
    assert_eq!(input.y, output.y);
}
