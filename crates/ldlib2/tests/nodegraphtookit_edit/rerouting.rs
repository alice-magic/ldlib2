//! `NgtWireReroutePointScenario` — a wire is double-clicked, and its point is dragged, pulled at and deleted.
//!
//! `GraphWireReroutePointTest` says what a point is to the graph. This is what it is to the mouse: that a double
//! click lands on the wire, that the point is in front of it, that the wire follows, and that both of its dots
//! have wires to give.

use glam::Vec2;
use ldlib2::nodegraph::gui::Hit;
use ldlib2::nodegraph::*;
use ldlib2::uitest::{Failure, TestContext};
use uuid::Uuid;

use crate::desk::*;
use crate::nodes::*;

/// `DRAG_UP`, in units of the canvas.
const DRAG_UP: f32 = 140.0;

/// The five nodes of the scenario by the ports that matter, and the wire there is.
struct Ports {
    source: PortKey,
    other: PortKey,
    inputs: [PortKey; 3],
    wire: Uuid,
}

fn open_graph(t: &mut TestContext) -> Result<(Desk, Ports), Failure> {
    let mut graph = graph();
    let producer = node(&mut graph, "test_add", 0.0, 0.0);
    let consumers = [0.0, 170.0, 340.0].map(|y| node(&mut graph, "test_add", 400.0, y));
    let other = node(&mut graph, "test_add", 0.0, 340.0);
    let ports = Ports {
        source: PortKey::output(producer, "out"),
        other: PortKey::output(other, "out"),
        inputs: consumers.map(|node| PortKey::input(node, "in1")),
        wire: wire(&mut graph, producer, consumers[0], "in1"),
    };
    Ok((open(t, "one wire", graph)?, ports))
}

/// The only point there is.
fn point(desk: &Desk) -> Result<Uuid, Failure> {
    let points: Vec<_> = desk.with(|_, graph| graph.reroute_points().map(|p| p.uid).collect());
    match points[..] {
        [point] => Ok(point),
        _ => Err(Failure::new(format!("There are {} points", points.len()))),
    }
}

/// Where the wires come to a point and where they leave it, on screen.
fn dots(desk: &Desk, point: Uuid) -> [Vec2; 2] {
    let dots = desk.with(|view, graph| view.scene(graph).dots(point));
    dots.unwrap().map(|dot| desk.on_screen(dot))
}

/// All of the wires lead from `source` through the one point, to these.
fn check_fan(
    t: &mut TestContext,
    desk: &Desk,
    source: &PortKey,
    inputs: &[PortKey],
) -> Result<(), Failure> {
    let point = point(desk)?;
    desk.with(|_, graph| {
        t.check_equals("wires", inputs.len(), graph.wires().count());
        t.check_equals("nodes", 5, graph.nodes().count());
        let through = graph.wires_through(point).len();
        t.check_equals("all go through the point", inputs.len(), through);
        t.check_equals(
            "all from one port",
            inputs.len(),
            graph.wires_for_port(source).len(),
        );
        for input in inputs {
            t.check(
                "each to its own",
                graph.connected_ports(source).contains(&input),
            );
        }
    });
    Ok(())
}

fn double_click_the_wire(t: &mut TestContext, desk: &Desk, wire: Uuid) -> Result<Uuid, Failure> {
    // Two stubs of the same length leave the middle of its ends where it is.
    let path = desk
        .with(|view, graph| view.scene(graph).wire_path(wire))
        .unwrap();
    let ends = path.points();
    let middle = desk.on_screen(ends[0].midpoint(ends[ends.len() - 1]));
    t.check_equals(
        "the wire is there",
        Some(Hit::Element(wire)),
        desk.hit(middle),
    );
    t.double_click(middle)?;
    point(desk)
}

#[test]
fn a_double_click_makes_a_point_that_the_wire_follows() {
    pass("a point on a wire", |t| {
        let (desk, ports) = open_graph(t)?;
        let bounds = |desk: &Desk| {
            desk.with(|view, graph| view.scene(graph).wire_path(ports.wire))
                .unwrap()
                .bounds()
        };
        let straight = bounds(&desk).size().y;
        let point = double_click_the_wire(t, &desk, ports.wire)?;
        check_fan(t, &desk, &ports.source, &ports.inputs[..1])?;
        let source = desk.with(|_, graph| graph.reroute_source(point).cloned());
        t.check_equals(
            "the point knows its source",
            Some(ports.source.clone()),
            source,
        );

        // Between its dots it is a handle, in front of the wire.
        let body = desk.on_screen(desk.area(point).center());
        t.hover(body)?;
        let hovered = desk.with(|view, graph| view.hovered(graph));
        t.check_equals("the pointer is on it", Some(Hit::Element(point)), hovered);
        let before = desk.area(point).min.y;
        let up = Vec2::new(0.0, -DRAG_UP * desk.with(|view, _| view.viewport.scale()));
        t.drag(body, body + up)?;
        let after = desk.area(point);
        let in_graph = desk.with(|_, graph| graph.position(point)).unwrap();
        t.check("it moved in the graph, too", in_graph.y < before - 10.0);
        let bent = bounds(&desk);
        t.check(
            "the wire goes further",
            bent.size().y > straight + DRAG_UP / 2.0,
        );
        t.check("and through it", bent.contains(after.center()));
        Ok(())
    });
}

#[test]
fn a_point_gives_and_takes_wires_and_leaves_without_them() {
    pass("a point with branches", |t| {
        let (desk, ports) = open_graph(t)?;
        let point = double_click_the_wire(t, &desk, ports.wire)?;
        let [_, departure] = dots(&desk, point);
        t.drag(departure, desk.connector(&ports.inputs[1]))?;
        check_fan(t, &desk, &ports.source, &ports.inputs[..2])?;

        // The other way: from a port onto the point.
        let [arrival, _] = dots(&desk, point);
        t.drag(desk.connector(&ports.inputs[2]), arrival)?;
        check_fan(t, &desk, &ports.source, &ports.inputs)?;

        let body = desk.on_screen(desk.area(point).center());
        t.drag(body, body - Vec2::new(40.0, 0.0))?;
        let center = desk.area(point).center();
        let wires = desk.with(|view, graph| {
            let paths = graph
                .wires()
                .map(|wire| view.scene(graph).wire_path(wire.uid).unwrap());
            paths.map(|path| path.bounds()).collect::<Vec<_>>()
        });
        t.check_equals("three wires", 3, wires.len());
        t.check(
            "all follow it",
            wires.iter().all(|wire| wire.contains(center)),
        );

        // The dot they arrive at takes all of them to another output.
        let [arrival, _] = dots(&desk, point);
        t.drag(arrival, desk.connector(&ports.other))?;
        check_fan(t, &desk, &ports.other, &ports.inputs)?;
        let left = desk.with(|_, graph| graph.wires_for_port(&ports.source).len());
        t.check_equals("the first has none", 0, left);

        t.click(desk.on_screen(desk.area(point).center()))?;
        t.key(KEY_DELETE, Default::default())?;
        desk.with(|_, graph| {
            t.check_equals("the point is gone", 0, graph.reroute_points().count());
            t.check_equals(
                "the wires are not",
                3,
                graph.wires_for_port(&ports.other).len(),
            );
        });
        t.key(KEY_Z, CTRL)?;
        t.check_equals("it is the one it was", point, self::point(&desk)?);
        check_fan(t, &desk, &ports.other, &ports.inputs)
    });
}
