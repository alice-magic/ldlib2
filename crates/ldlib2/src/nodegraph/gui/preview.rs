//! `GraphPreview` — the graph as a map, in a small box.
//!
//! It is a list of [`DrawItem`]s like the canvas, and not something thinner, because there is nothing
//! more to it even in Java: a box in its colour for each node, an edge around those that are selected,
//! and one around what the canvas shows. The other half is arithmetic, from a place on the map to one on
//! the canvas and back, and [`GraphView::navigate`] is that.
//!
//! In Java both halves work the scale and the corner out for themselves, by the same six lines. Here it
//! is one `Map`.

use glam::Vec2;
use uuid::Uuid;

use super::area::Area;
use super::canvas::GraphView;
use super::draw::{DrawItem, node_color};
use super::scene::Scene;
use crate::nodegraph::graph::GraphModel;

/// `PADDING` — around everything, on the canvas.
const PADDING: f32 = 20.0;
/// `HIGHLIGHT_COLOR`.
const HIGHLIGHT_COLOR: i32 = 0xFF44_88FF_u32 as i32;
/// `VIEWPORT_BORDER_COLOR`.
const VIEWPORT_COLOR: i32 = 0x88FF_FFFF_u32 as i32;

/// Where the canvas is on the map.
struct Map {
    nodes: Vec<(Uuid, Area)>,
    /// `computeNodesBounds`.
    around_nodes: Area,
    /// `minimapScale`.
    scale: f32,
    /// Where the corner of the canvas would be.
    origin: Vec2,
}

impl Map {
    /// `computeBounds` — everything there is and what is seen, in the middle of `area`. `None` for a graph
    /// without nodes, and for an `area` without room.
    fn new(view: &GraphView, graph: &GraphModel, area: Area) -> Option<Self> {
        // Where the graph has them. One that is dragged is moved when it is let go.
        let scene = Scene::new(graph, &view.measures, view.preferences.wire_style);
        let nodes = graph.nodes().map(|node| node.uid);
        let nodes = nodes.filter_map(|uid| Some((uid, scene.area(uid)?)));
        let nodes: Vec<_> = nodes.collect();
        let around_nodes = nodes.iter().map(|(_, area)| *area).reduce(Area::union)?;
        if !area.size().cmpgt(Vec2::ZERO).all() {
            return None;
        }
        let whole = around_nodes.union(view.viewport.visible()).grown(PADDING);
        let scale = (area.size() / whole.size()).min_element();
        Some(Self {
            nodes,
            around_nodes,
            scale,
            origin: area.center() - whole.center() * scale,
        })
    }

    fn on_map(&self, area: Area) -> Area {
        Area {
            min: self.origin + area.min * self.scale,
            max: self.origin + area.max * self.scale,
        }
    }
}

impl GraphView {
    /// `GraphPreview.drawBackgroundAdditional` — the map, in `area` on screen. Clip it to that.
    pub fn preview(&self, graph: &GraphModel, area: Area) -> Vec<DrawItem> {
        let Some(map) = Map::new(self, graph, area) else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for (uid, node) in &map.nodes {
            let area = map.on_map(*node);
            let color = node_color(graph, *uid);
            items.push(DrawItem::Fill { area, color });
            if self.is_selected(graph, *uid) {
                let color = HIGHLIGHT_COLOR;
                items.push(DrawItem::Border { area, color });
            }
        }
        items.push(DrawItem::Border {
            area: map.on_map(self.viewport.visible()),
            color: VIEWPORT_COLOR,
        });
        items
    }

    /// `navigateTo` — shows what is `at` that place of the map in `area`. Some node always stays in view.
    pub fn navigate(&mut self, graph: &GraphModel, area: Area, at: Vec2) {
        let Some(map) = Map::new(self, graph, area) else {
            return;
        };
        self.viewport.center_on((at - map.origin) / map.scale);
        let size = self.viewport.visible().size();
        let nodes = map.around_nodes;
        let offset = self.viewport.offset().min(nodes.max).max(nodes.min - size);
        self.viewport.set_offset(offset);
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{graph, measure, pair};
    use super::super::preferences::Preferences;
    use super::*;

    const MAP: Area = Area {
        min: Vec2::new(1000.0, 0.0),
        max: Vec2::new(1100.0, 100.0),
    };

    fn view(graph: &GraphModel) -> GraphView {
        let mut view = GraphView::new(graph, Preferences::default());
        view.measures = measure(graph);
        view.viewport.area = Area::new(Vec2::ZERO, Vec2::new(400.0, 200.0));
        view
    }

    #[test]
    fn every_node_and_the_view_are_on_the_map() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        graph.set_color(first, Some(0x1112_2334));
        let mut view = view(&graph);
        view.select(&graph, [second]);
        let items = view.preview(&graph, MAP);
        // 400 by 200 with 20 around it, into 100 by 100.
        let scale = 100.0 / 440.0;
        let at = |x: f32, y: f32| MAP.min + Vec2::new(x + 20.0, y - 100.0) * scale + Vec2::Y * 50.0;
        let [
            DrawItem::Fill { area, color },
            DrawItem::Fill { color: plain, .. },
            DrawItem::Border { area: around, .. },
            DrawItem::Border { area: seen, .. },
        ] = &items[..]
        else {
            panic!("{items:?}");
        };
        assert!(area.min.distance(at(0.0, 0.0)) < 1e-3);
        assert!(area.max.distance(at(100.0, 50.0)) < 1e-3);
        assert_eq!(
            (*color, *plain),
            (0xFF12_2334_u32 as i32, 0xFF55_5555_u32 as i32)
        );
        assert!(around.min.distance(at(300.0, 0.0)) < 1e-3);
        assert!(seen.max.distance(at(400.0, 200.0)) < 1e-3);
    }

    #[test]
    fn a_click_on_the_map_goes_there_and_never_away_from_everything() {
        let mut graph = graph();
        pair(&mut graph);
        let mut view = view(&graph);
        let there = |view: &GraphView| Map::new(view, &graph, MAP).unwrap();
        let map = there(&view);
        let node = map.origin + Vec2::new(350.0, 25.0) * map.scale;
        view.navigate(&graph, MAP, node);
        let center = view.viewport.visible().center();
        assert!(center.distance(Vec2::new(350.0, 25.0)) < 1e-2, "{center}");

        view.navigate(&graph, MAP, Vec2::new(-1e6, 1e6));
        assert_eq!(view.viewport.visible().max.x, 0.0);
        assert_eq!(view.viewport.visible().min.y, 50.0);
    }

    #[test]
    fn there_is_no_map_of_nothing() {
        let mut graph = graph();
        let mut view = view(&graph);
        assert!(view.preview(&graph, MAP).is_empty());
        view.navigate(&graph, MAP, Vec2::ZERO);
        assert_eq!(view.viewport.offset(), Vec2::ZERO);
        pair(&mut graph);
        view.measures = measure(&graph);
        assert!(view.preview(&graph, Area::default()).is_empty());
    }
}
