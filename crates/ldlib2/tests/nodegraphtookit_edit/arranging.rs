//! `NgtAutoLayoutScenario` — the menu's *auto layout*, on a graph that is scrambled on purpose: what it starts
//! with is the furthest to the right, and what it ends with up left.
//!
//! What the algorithms do is tested with them. What only a canvas can say is whether the wires become the right
//! edges, and what becomes of a placemat: with one selected it moves as one piece, and with what is on it
//! selected, it grows around that.

use glam::Vec2;
use ldlib2::nodegraph::gui::scene::PLACEMAT_TITLE_HEIGHT;
use ldlib2::nodegraph::gui::{Area, Command, GraphLayoutAlgorithm};
use ldlib2::nodegraph::*;
use ldlib2::uitest::{Failure, TestContext};
use uuid::Uuid;

use crate::desk::*;
use crate::nodes::*;

/// `HUG` — how much room there is around the pair on its placemat.
const HUG: f32 = 8.0;

/// n0, n1, n2, n3, one into the next, and a pair whose second leads into n1.
fn scrambled() -> (GraphModel, [Uuid; 4], [Uuid; 2]) {
    let mut graph = graph();
    let places = [(620.0, 120.0), (180.0, 430.0), (720.0, 640.0), (90.0, 60.0)];
    let chain = places.map(|(x, y)| node(&mut graph, "test_add", x, y));
    let pair = [(-420.0, 240.0), (-200.0, 620.0)];
    let pair = pair.map(|(x, y)| node(&mut graph, "test_add", x, y));
    for ends in chain.windows(2) {
        wire(&mut graph, ends[0], ends[1], "in1");
    }
    wire(&mut graph, pair[0], pair[1], "in1");
    wire(&mut graph, pair[1], chain[1], "in2");
    (graph, chain, pair)
}

/// `dispatchLayout`, with these selected.
fn arrange(
    t: &mut TestContext,
    desk: &Desk,
    selection: &[Uuid],
    algorithm: GraphLayoutAlgorithm,
) -> Result<(), Failure> {
    let done = desk.with(|view, graph| {
        view.select(graph, selection.iter().copied());
        let command = Command::AutoLayout {
            selection: view.selection().to_vec(),
            algorithm,
            grid: view.preferences.grid(),
        };
        view.dispatch(graph, command)
    });
    t.require("it was arranged", done.is_ok())?;
    desk.frame(t)
}

/// `checkNoOverlap`.
fn check_apart(t: &mut TestContext, desk: &Desk, nodes: &[Uuid]) {
    let areas: Vec<_> = nodes.iter().map(|node| desk.area(*node)).collect();
    for (index, a) in areas.iter().enumerate() {
        for b in &areas[index + 1..] {
            let is_apart =
                (a.max - b.min).min_element() <= 0.5 || (b.max - a.min).min_element() <= 0.5;
            t.check(&format!("{a:?} is not on {b:?}"), is_apart);
        }
    }
}

/// Whether one is left of the other, with nothing in common.
fn check_before(t: &mut TestContext, desk: &Desk, left: Uuid, right: Uuid) {
    let (left, right) = (desk.area(left), desk.area(right));
    let is_before = left.max.x <= right.min.x + 0.5;
    t.check(&format!("{left:?} is before {right:?}"), is_before);
}

/// `covers`.
fn covers(outer: Area, inner: Area) -> bool {
    outer.grown(0.5).covers(inner)
}

fn corners(desk: &Desk, uids: &[Uuid]) -> Vec<Vec2> {
    uids.iter().map(|uid| desk.area(*uid).min).collect()
}

/// `wrapPairInTightPlacemat` — one above the other, with a placemat that is too narrow for the two side by
/// side.
fn wrap(desk: &Desk, [head, tail]: [Uuid; 2]) -> Uuid {
    let (above, below) = (desk.area(head).size(), desk.area(tail).size());
    let origin = Vec2::new(-900.0, 1200.0);
    let step = above.y + 30.0;
    let bar = Vec2::new(0.0, PLACEMAT_TITLE_HEIGHT);
    desk.with(|_, graph| {
        graph.set_position(head, origin);
        graph.set_position(tail, origin + Vec2::new(0.0, step));
        let inside = Vec2::new(above.x.max(below.x), step + below.y);
        let size = inside + bar + Vec2::splat(HUG * 2.0);
        graph.create_placemat("Group", origin - bar - Vec2::splat(HUG), size)
    })
}

/// What is on a placemat.
fn contained(desk: &Desk, mat: Uuid) -> usize {
    desk.with(|view, graph| {
        let on_it = graph.contained_nodes(mat, &|node| view.measures.size(node));
        on_it.len()
    })
}

/// The whole graph, by the menu.
#[test]
fn the_menu_arranges_the_graph_along_its_wires() {
    pass("auto layout by menu", |t| {
        let (graph, chain, _) = scrambled();
        let desk = open(t, "a scrambled graph", graph)?;
        let is_sorted = |desk: &Desk| desk.area(chain[0]).min.x < desk.area(chain[3]).min.x;
        t.check("it is scrambled", !is_sorted(&desk));

        let menu = desk.open_context_menu(t)?;
        t.check_equals(
            "there is a branch for it",
            1,
            count(&menu, "graph.auto_layout"),
        );
        let branch = open_branch(t, &menu, "graph.auto_layout")?;
        for algorithm in GraphLayoutAlgorithm::ALL {
            let name = algorithm.translation_key();
            t.check_equals(name, 1, count(&branch, name));
        }
        pick_from(
            t,
            branch,
            &[GraphLayoutAlgorithm::Layered.translation_key()],
        )?;
        t.check("it was sorted", is_sorted(&desk));
        desk.frame(t)?;

        let (nodes, wires) = desk.with(|_, graph| {
            let nodes: Vec<_> = graph.nodes().map(|node| node.uid).collect();
            let wires = graph.wires().map(|wire| (wire.from.node, wire.to.node));
            (nodes, wires.collect::<Vec<_>>())
        });
        t.check_equals("all the wires", 5, wires.len());
        for (from, to) in wires {
            check_before(t, &desk, from, to);
        }
        for ends in chain.windows(2) {
            check_before(t, &desk, ends[0], ends[1]);
        }
        check_apart(t, &desk, &nodes);
        Ok(())
    });
}

/// What is on a placemat, and then the placemat.
#[test]
fn a_placemat_grows_around_what_is_on_it_and_moves_with_it() {
    pass("auto layout on a placemat", |t| {
        let (graph, chain, pair) = scrambled();
        let desk = open(t, "a scrambled graph", graph)?;
        let mat = wrap(&desk, pair);
        t.frames(2)?;
        t.check_equals("both are on it", 2, contained(&desk, mat));
        let before = desk.area(mat);
        arrange(t, &desk, &pair, GraphLayoutAlgorithm::Layered)?;
        check_before(t, &desk, pair[0], pair[1]);
        let after = desk.area(mat);
        t.check("it got wider", after.size().x > before.size().x);
        t.check("and covers all it did", covers(after, before));
        for node in pair {
            t.check("with the node on it", covers(after, desk.area(node)));
        }
        t.check_equals("both are still on it", 2, contained(&desk, mat));

        let offsets = |desk: &Desk| {
            let corners = corners(desk, &[mat, pair[0], pair[1]]);
            [corners[1] - corners[0], corners[2] - corners[0]]
        };
        let (offsets_before, corner) = (offsets(&desk), desk.area(mat).min);
        arrange(t, &desk, &[mat, chain[3]], GraphLayoutAlgorithm::Layered)?;
        t.check("it moved", desk.area(mat).min != corner);
        for (before, after) in offsets_before.into_iter().zip(offsets(&desk)) {
            let is_same = before.distance(after) < 0.5;
            t.check(&format!("{after} is {before} from its corner"), is_same);
        }
        t.check_equals("both are on it yet", 2, contained(&desk, mat));
        Ok(())
    });
}

/// The two other algorithms, and undo.
#[test]
fn a_selection_is_arranged_by_itself_and_put_back() {
    use GraphLayoutAlgorithm::{ForceDirected, Grid};
    pass("auto layout of a selection", |t| {
        let (graph, chain, pair) = scrambled();
        let desk = open(t, "a scrambled graph", graph)?;
        let mat = wrap(&desk, pair);
        t.frames(2)?;
        arrange(t, &desk, &chain, Grid)?;
        let distinct = |part: fn(Vec2) -> f32| {
            let mut found: Vec<f32> = Vec::new();
            for at in corners(&desk, &chain).into_iter().map(part) {
                if found.iter().all(|other| (other - at).abs() >= 0.5) {
                    found.push(at);
                }
            }
            found.len()
        };
        t.check_equals("two columns", 2, distinct(|at| at.x));
        t.check_equals("and two rows", 2, distinct(|at| at.y));
        check_apart(t, &desk, &chain);

        let nodes = [&chain[..], &pair].concat();
        arrange(t, &desk, &nodes, ForceDirected)?;
        check_apart(t, &desk, &nodes);

        // Only one wire is left among these, and what is not connected must not fly apart.
        let loose = [chain[0], chain[2], chain[3], pair[0]];
        arrange(t, &desk, &loose, ForceDirected)?;
        let areas = loose.map(|node| desk.area(node));
        let content: f32 = areas.iter().map(|area| area.size().element_product()).sum();
        let framed = areas.into_iter().reduce(Area::union).unwrap();
        let framed = framed.size().element_product();
        t.check(
            &format!("{framed} is under 12 times {content}"),
            framed < content * 12.0,
        );
        check_apart(t, &desk, &loose);
        let size = desk.area(mat).size();
        t.check(
            &format!("the placemat did not follow, {size}"),
            size.max_element() < 2000.0,
        );

        let all = [&nodes[..], &[mat]].concat();
        let boxes = |desk: &Desk| all.iter().map(|uid| desk.area(*uid)).collect::<Vec<_>>();
        let before = boxes(&desk);
        arrange(t, &desk, &[], Grid)?;
        t.check("something moved", boxes(&desk) != before);
        t.focus("#graph")?;
        t.key(KEY_Z, CTRL)?;
        t.check_equals("and is back", before, boxes(&desk));
        Ok(())
    });
}
