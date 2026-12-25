//! `NgtSnapScenario` — a node is dragged by its title, and lines up with the grid or with others.
//!
//! What lines up with what is tested in `nodegraph::gui::snap`. What a canvas has to get right is what goes in
//! there: the whole box and not its corner, one offset for all that is dragged, and that a node lands where it
//! was shown.

use glam::Vec2;
use ldlib2::nodegraph::gui::{PreferenceStore, Preferences, SnapAnchor, WireRouteStyle};
use ldlib2::uitest::{Failure, InputEvent, TestContext};
use uuid::Uuid;

use crate::desk::*;
use crate::nodes::*;

/// `MISS_BY` — how far from the neighbour's edge a drag ends, on the canvas. Near enough to be caught.
const MISS_BY: f32 = 3.0;

/// The nodes of the scenario: two in a column, one to drag into it, and one far off.
struct Nodes {
    anchor: Uuid,
    mate: Uuid,
    mover: Uuid,
    far: Uuid,
}

fn open_graph(t: &mut TestContext) -> Result<(Desk, Nodes), Failure> {
    let mut graph = graph();
    let mut add = |x, y| node(&mut graph, "test_add", x, y);
    let nodes = Nodes {
        anchor: add(0.0, 0.0),
        mate: add(0.0, 700.0),
        mover: add(420.0, 320.0),
        far: add(900.0, 0.0),
    };
    let desk = open(t, "four nodes", graph)?;
    let preferences = desk.with(|view, _| view.preferences);
    t.check("both kinds of snapping are on", preferences.snap_to_grid);
    t.check(
        "both kinds of snapping are on",
        preferences.snap_to_elements,
    );
    Ok((desk, nodes))
}

fn position(desk: &Desk, node: Uuid) -> Vec2 {
    desk.with(|_, graph| graph.position(node)).unwrap()
}

/// Takes a node by its title that far over the canvas, and holds it there.
fn carry(t: &mut TestContext, desk: &Desk, node: Uuid, by: Vec2) -> Result<(), Failure> {
    let from = desk.title(node);
    let by = by * desk.with(|view, _| view.viewport.scale());
    t.step("take hold of a node and carry it", |t| {
        for event in [
            InputEvent::Move(from),
            InputEvent::Press(0),
            InputEvent::Move(from + by / 2.0),
            InputEvent::Move(from + by),
        ] {
            t.deliver(event)?;
            t.frame()?;
        }
        Ok(())
    })
}

fn drop(t: &mut TestContext) -> Result<(), Failure> {
    t.step("drop it", |t| t.deliver(InputEvent::Release(0)).map(|_| ()))
}

fn guide_count(desk: &Desk) -> usize {
    desk.with(|view, _| view.guides().len())
}

/// The grid by itself: the edge or the middle that is nearest to a line is on it, so nothing goes further than
/// half a cell.
#[test]
fn the_grid_takes_a_node_by_its_nearest_edge() {
    pass("snap to the grid", |t| {
        let (desk, nodes) = open_graph(t)?;
        t.check_equals("nothing is dragged, and no guide", 0, guide_count(&desk));
        let wanted = Vec2::new(37.4, 21.9);
        let (offset, area, grid) = desk.with(|view, graph| {
            view.preferences.snap_to_elements = false;
            let result = view.resolve_drag(graph, &[nodes.mover], wanted, false);
            assert!(result.guides.is_empty(), "the grid has none");
            let area = view.scene(graph).area(nodes.mover).unwrap();
            (result.offset, area, view.preferences.grid().unwrap())
        });
        t.check_equals("the grid", 16.0, grid);
        for axis in [0, 1] {
            let on_line = |at: f32| (at - (at / grid).round() * grid).abs() < 0.01;
            let (start, size) = (area.min[axis] + offset[axis], area.size()[axis]);
            let parts = [start, start + size / 2.0, start + size];
            t.check(
                &format!("one of {parts:?} is on a line"),
                parts.into_iter().any(on_line),
            );
            let moved = (offset[axis] - wanted[axis]).abs();
            t.check(
                &format!("{moved} is half a cell at most"),
                moved <= grid / 2.0 + 0.01,
            );
        }
        Ok(())
    });
}

/// Near the edge of a column, with a guide through all that are in it. Then with the key held that turns it
/// off, and with the setting off.
#[test]
fn a_node_lines_up_with_a_column_unless_it_is_not_to() {
    pass("snap to a neighbour", |t| {
        let (desk, nodes) = open_graph(t)?;
        let short_of_it = |desk: &Desk| {
            let to = position(desk, nodes.anchor).x + MISS_BY;
            Vec2::new(to - position(desk, nodes.mover).x, 0.0)
        };
        carry(t, &desk, nodes.mover, short_of_it(&desk))?;
        let guides = desk.with(|view, _| view.guides().to_vec());
        t.check_equals("one guide", 1, guides.len());
        let guide = guides[0];
        let anchor = position(&desk, nodes.anchor).x;
        t.check("up and down", guide.vertical);
        t.check(
            "through the neighbour's edge",
            (guide.position - anchor).abs() < 0.5,
        );
        t.check_equals("by its start", SnapAnchor::Start, guide.anchor);
        let mate = position(&desk, nodes.mate).y;
        t.check("down to the last in the column", guide.end >= mate);
        drop(t)?;
        let landed = position(&desk, nodes.mover).x;
        t.check("it landed in the column", (landed - anchor).abs() < 0.01);
        t.check_equals("and the guide is gone", 0, guide_count(&desk));

        // From somewhere else, or there would be nothing to refuse.
        let put_away = |desk: &Desk| {
            desk.with(|_, graph| {
                let at = graph.position(nodes.mover).unwrap();
                graph.set_position(nodes.mover, at.with_x(anchor + 260.0));
            });
        };
        put_away(&desk);
        t.frame()?;
        t.key_down(LEFT_ALT)?;
        carry(t, &desk, nodes.mover, short_of_it(&desk))?;
        t.check_equals("with the key held there is none", 0, guide_count(&desk));
        drop(t)?;
        t.key_up(LEFT_ALT)?;
        let landed = position(&desk, nodes.mover).x;
        let missed = landed - anchor;
        t.check(
            &format!("it stayed {missed} off"),
            (missed - MISS_BY).abs() < 0.5,
        );

        put_away(&desk);
        desk.with(|view, _| view.preferences.snap_to_elements = false);
        t.frame()?;
        carry(t, &desk, nodes.mover, short_of_it(&desk))?;
        t.check_equals("nor with the setting off", 0, guide_count(&desk));
        drop(t)
    });
}

/// Two that are dragged at once are not drawn to a line each.
#[test]
fn several_keep_their_distance() {
    pass("snap several", |t| {
        let (desk, nodes) = open_graph(t)?;
        let gap = |desk: &Desk| position(desk, nodes.far) - position(desk, nodes.anchor);
        let before = gap(&desk);
        desk.with(|view, graph| view.select(graph, [nodes.anchor, nodes.far]));
        carry(t, &desk, nodes.anchor, Vec2::new(53.5, 29.5))?;
        drop(t)?;
        t.check(
            "they are as far apart",
            (gap(&desk) - before).length() < 0.01,
        );
        t.check(
            "and went somewhere",
            position(&desk, nodes.anchor).y.abs() > 1.0,
        );
        Ok(())
    });
}

/// *The setup is remembered per graph type.* A view here is given its preferences, and whoever opens it has the
/// store, see `nodegraph::gui::preferences`.
#[test]
fn a_canvas_is_set_up_as_it_was_for_its_kind_of_graph() {
    let folder = std::env::temp_dir().join(format!("ldlib2-ngt-snap-{}", Uuid::new_v4()));
    let file = folder.join("graph_view.json");
    let chosen = Preferences {
        snap_to_grid: false,
        grid_snap_size: 24.0,
        snap_to_elements: false,
        wire_style: WireRouteStyle::Octilinear,
    };
    let mut store = PreferenceStore::open(&file);
    let put = store.put("TestGraph", chosen);
    // Out of the file, and not out of what was written.
    let read = PreferenceStore::open(&file);
    // Before anything can fail.
    std::fs::remove_dir_all(&folder).unwrap();
    put.unwrap();
    assert_eq!(store.get("TestGraph"), chosen);
    let store = read;
    assert_eq!(store.get("TestGraph"), chosen);
    assert_eq!(store.get("AnnotatedOtherGraph"), Preferences::default());
}
