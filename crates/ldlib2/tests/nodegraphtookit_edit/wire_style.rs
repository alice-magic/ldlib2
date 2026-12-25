//! `NgtWireStyleScenario` — which way wires go is picked from the menu, and is only how they look.
//!
//! The ways themselves are tested in `nodegraph::gui::wire`. Three wires go through all there is to them: one
//! that is flatter than 45°, one that is steeper, and one that runs backwards.

use glam::Vec2;
use ldlib2::nodegraph::gui::{Area, DrawItem, Hit, WirePath, WireRouteStyle};
use ldlib2::nodegraph::*;
use ldlib2::uitest::{Failure, TestContext};
use uuid::Uuid;

use crate::desk::*;
use crate::nodes::*;

/// `TOLERANCE`.
const TOLERANCE: f32 = 0.05;
/// `MAX_GENTLE_TURN` — how far a curve may turn anywhere, in degrees.
const MAX_GENTLE_TURN: f32 = 45.0;
/// `TIGHT_BEND_SPAN` — and how short it has to be where it turns further.
const TIGHT_BEND_SPAN: f32 = 25.0;

/// The three wires of the scenario.
#[derive(Clone, Copy)]
struct Wires {
    shallow: Uuid,
    steep: Uuid,
    backward: Uuid,
}

impl Wires {
    fn all(self) -> [Uuid; 3] {
        [self.shallow, self.steep, self.backward]
    }
}

fn open_graph(t: &mut TestContext) -> Result<(Desk, Wires), Failure> {
    let mut graph = graph();
    let producer = node(&mut graph, "test_add", 0.0, 260.0);
    let mut to = |x, y| {
        let consumer = node(&mut graph, "test_add", x, y);
        wire(&mut graph, producer, consumer, "in1")
    };
    let wires = Wires {
        shallow: to(460.0, 330.0),
        steep: to(360.0, 700.0),
        backward: to(-460.0, 560.0),
    };
    Ok((open(t, "three wires", graph)?, wires))
}

fn path(desk: &Desk, wire: Uuid) -> WirePath {
    desk.with(|view, graph| view.scene(graph).wire_path(wire))
        .unwrap()
}

/// `checkBoxes` — in Java a wire is left out when the box around it is out of view, and that must have all of
/// its way in it. So each wire is looked at through a window so small that nothing else says it is there.
fn check_seen(t: &mut TestContext, desk: &Desk, wires: Wires) {
    const WINDOW: Vec2 = Vec2::splat(8.0);
    for wire in wires.all() {
        for at in path(desk, wire).points() {
            let is_seen = desk.with(|view, graph| {
                let whole = view.viewport.clone();
                view.viewport.area = Area::new(Vec2::ZERO, WINDOW);
                view.viewport.set_scale(1.0);
                view.viewport.center_on(*at);
                let items = view.draw(graph);
                view.viewport = whole;
                items
                    .iter()
                    .any(|item| matches!(item, DrawItem::Line { .. }))
            });
            t.check(&format!("the wire is seen at {at}"), is_seen);
        }
    }
}

/// `checkRoutes` — every piece runs along an axis, or where it `may` at 45°.
fn check_pieces(t: &mut TestContext, desk: &Desk, wires: Wires, may: bool) {
    for wire in wires.all() {
        let path = path(desk, wire);
        t.check("it has a way", path.points().len() >= 2);
        for ends in path.points().windows(2) {
            let by = (ends[1] - ends[0]).abs();
            let is_straight = by.min_element() < TOLERANCE;
            let is_legal = is_straight || may && (by.x - by.y).abs() < TOLERANCE;
            t.check(&format!("a piece goes by {by}"), is_legal);
        }
    }
}

fn set_style(t: &mut TestContext, desk: &Desk, style: WireRouteStyle) -> Result<(), Failure> {
    desk.with(|view, _| view.preferences.wire_style = style);
    t.frame()
}

fn check_count(t: &mut TestContext, desk: &Desk, wires: Wires, count: usize) {
    for wire in wires.all() {
        t.check_equals("points on the way", count, path(desk, wire).points().len());
    }
}

/// `rememberPorts` and `checkPortsUnchanged`.
fn ends(desk: &Desk) -> Vec<(PortKey, PortKey)> {
    desk.with(|_, graph| {
        let ends = graph
            .wires()
            .map(|wire| (wire.from.clone(), wire.to.clone()));
        ends.collect()
    })
}

#[test]
fn a_style_picked_from_the_menu_changes_the_way_and_not_the_wire() {
    pass("wire style", |t| {
        let (desk, wires) = open_graph(t)?;
        let style = |desk: &Desk| desk.with(|view, _| view.preferences.wire_style);
        t.check_equals("it starts out as", WireRouteStyle::Default, style(&desk));
        check_count(t, &desk, wires, 4);
        let before = ends(&desk);
        t.check_equals("three wires", 3, before.len());

        let menu = desk.open_context_menu(t)?;
        t.check_equals(
            "there is a branch for it",
            1,
            count(&menu, "graph.wire_style"),
        );
        let branch = open_branch(t, &menu, "graph.wire_style")?;
        for style in WireRouteStyle::ALL {
            let name = style.translation_key();
            t.check_equals(name, 1, count(&branch, name));
        }
        pick_from(t, branch, &[WireRouteStyle::Octilinear.translation_key()])?;
        t.check_equals("it was picked", WireRouteStyle::Octilinear, style(&desk));
        check_pieces(t, &desk, wires, true);
        check_seen(t, &desk, wires);
        t.check_equals("the ports are the same", before.clone(), ends(&desk));

        // One that turns back has to leave the box between its ends.
        let points = path(&desk, wires.backward).points().to_vec();
        let furthest = points.iter().map(|at| at.x).fold(f32::MIN, f32::max);
        t.check(
            "the one backwards goes around",
            furthest > points[0].x + 1.0,
        );

        // And is still what one clicks on, in the middle of its longest piece, far from the line between
        // its ends.
        let steep = path(&desk, wires.steep);
        let length = |ends: &&[Vec2]| ends[0].distance(ends[1]);
        let pieces = steep.points().windows(2);
        let longest = pieces
            .max_by(|a, b| length(a).total_cmp(&length(b)))
            .unwrap();
        let middle = desk.on_screen(longest[0].midpoint(longest[1]));
        t.check_equals("a hit", Some(Hit::Element(wires.steep)), desk.hit(middle));
        t.click(middle)?;
        let selected = desk.with(|view, _| view.selection().to_vec());
        t.check_equals("a click selects it", vec![wires.steep], selected);

        set_style(t, &desk, WireRouteStyle::Orthogonal)?;
        check_pieces(t, &desk, wires, false);
        check_seen(t, &desk, wires);
        t.check_equals("the ports are the same", before.clone(), ends(&desk));
        set_style(t, &desk, WireRouteStyle::Straight)?;
        check_count(t, &desk, wires, 2);
        check_seen(t, &desk, wires);
        set_style(t, &desk, WireRouteStyle::Default)?;
        check_count(t, &desk, wires, 4);
        t.check_equals("the ports are the same", before, ends(&desk));
        Ok(())
    });
}

/// The *curved* part of the scenario, with `checkNoKinks`: a curve may turn sharply where its pieces are short,
/// and between two long ones that would be a corner.
#[test]
fn a_curve_has_no_corners() {
    pass("curved wires", |t| {
        let (desk, wires) = open_graph(t)?;
        let before = ends(&desk);
        set_style(t, &desk, WireRouteStyle::Curved)?;
        for wire in wires.all() {
            let points = path(&desk, wire).points().to_vec();
            t.check("it is sampled", points.len() > 4);
            for ends in points.windows(3) {
                let (into, out) = (ends[1] - ends[0], ends[2] - ends[1]);
                if into.length() < 1e-3 || out.length() < 1e-3 {
                    continue;
                }
                let turn = into.angle_to(out).abs().to_degrees();
                let longest = into.length().max(out.length());
                let is_gentle = turn <= MAX_GENTLE_TURN || longest < TIGHT_BEND_SPAN;
                t.check(&format!("it turns by {turn} within {longest}"), is_gentle);
            }
        }
        check_seen(t, &desk, wires);
        t.check_equals("the ports are the same", before, ends(&desk));
        Ok(())
    });
}
