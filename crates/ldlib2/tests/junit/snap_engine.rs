//! `SnapEngineTest` — where a node lands that is dragged near others or a grid.
//!
//! All but these three are in `nodegraph::gui::snap`, some with Java's numbers.

use glam::Vec2;
use ldlib2::nodegraph::gui::snap::snap;
use ldlib2::nodegraph::gui::{Area, Reach, SnapAnchor, SnapSettings};

fn area(x: f32, y: f32, width: f32, height: f32) -> Area {
    Area::new(Vec2::new(x, y), Vec2::new(width, height))
}

/// `anchorsReadTheRectangleTheWayTheyClaimTo`.
#[test]
fn an_anchor_is_an_edge_or_the_middle() {
    let own = area(10.0, 20.0, 100.0, 50.0);
    for (anchor, x, y) in [
        (SnapAnchor::Start, 10.0, 20.0),
        (SnapAnchor::Center, 60.0, 45.0),
        (SnapAnchor::End, 110.0, 70.0),
    ] {
        assert_eq!((anchor.of(own, 0), anchor.of(own, 1)), (x, y));
    }
}

/// `alignmentTurnedOffFallsStraightThroughToTheGrid`, with a neighbour that would have had it.
#[test]
fn without_alignment_a_neighbour_is_nobody() {
    let (moving, neighbour) = (area(15.0, 0.0, 50.0, 30.0), area(18.0, 200.0, 50.0, 30.0));
    let grid = SnapSettings {
        grid: Some(16.0),
        align: None,
    };
    let result = snap(moving, &[neighbour], grid);
    assert_eq!(result.offset.x, 1.0);
    assert!(result.guides.is_empty());
}

/// `aGuideAlwaysCoversTheDraggedRectangleItself`, which sticks out past everyone on the line.
#[test]
fn a_guide_reaches_over_what_is_dragged() {
    let align = SnapSettings {
        grid: None,
        align: Some(Reach {
            threshold: 8.0,
            range: 1000.0,
        }),
    };
    let moving = area(100.0, 2000.0, 50.0, 30.0);
    let result = snap(moving, &[area(103.0, 1900.0, 50.0, 30.0)], align);
    let [guide] = result.guides[..] else {
        panic!("{result:?}");
    };
    assert_eq!((guide.start, guide.end), (1900.0, 2030.0));
}
