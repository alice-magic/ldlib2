//! Where everything on the canvas is, worked out from the graph and what its widgets measured.
//!
//! This is what `modelElements` is asked for in Java. There every node, port, wire and dot has an
//! element, and to know where a wire ends is to look up two elements and project both through the window
//! and back. Here a position is the graph's, and only what a layout decides is not: how large a node
//! came out, and where on it a port is. Whoever lays the nodes out writes that into [`Measures`], and a
//! [`Scene`] is the two together, for as long as somebody looks.
//!
//! A drag is part of it. Java writes the new places into the layout of the elements and leaves the graph
//! as it was, and the wires follow because they ask the elements. [`Scene::moving`] is the same trick.
//!
//! **Deviations.** A wire whose port has not been measured is nowhere. In Java such a port is at the
//! corner of the window, and so is the end of the wire.

use std::collections::HashMap;

use glam::Vec2;
use uuid::Uuid;

use super::area::Area;
use super::wire::{WireEnd, WirePath, WireRouteStyle};
use crate::nodegraph::element::Capabilities;
use crate::nodegraph::graph::{ElementRef, GraphModel};
use crate::nodegraph::port::{PortDirection, PortKey};
use crate::nodegraph::wire::WireReroutePointModel;

/// `PlacematElement.TITLE_BAR_HEIGHT` — the part of a placemat it is held by.
pub const PLACEMAT_TITLE_HEIGHT: f32 = 29.0;
/// `StickyNoteElement.HEADER_HEIGHT` — what is left of a note that is collapsed.
pub const NOTE_HEADER_HEIGHT: f32 = 14.0;

/// What the layout of a node or a block came to.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NodeBox {
    /// How far a block is from the corner of its context. Zero for a node, which is where the graph has
    /// it.
    pub offset: Vec2,
    /// `getSizeWidth` and `getSizeHeight`.
    pub size: Vec2,
    /// How high the title is. A collapsed node has its wires at the ends of it.
    pub title_height: f32,
}

/// The sizes only a layout knows. The widgets of a node fill it in on
/// [`LayoutChanged`](crate::gui::ui::widget::EventKind::LayoutChanged).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Measures {
    nodes: HashMap<Uuid, NodeBox>,
    ports: HashMap<PortKey, Vec2>,
}

impl Measures {
    /// Of a node or a block. A placemat or a note is as large as the graph has it, unless this says
    /// otherwise.
    pub fn set_node(&mut self, uid: Uuid, measured: NodeBox) {
        self.nodes.insert(uid, measured);
    }

    /// The middle of a port's connector, from the corner of its own node or block.
    pub fn set_port(&mut self, port: PortKey, connector: Vec2) {
        self.ports.insert(port, connector);
    }

    /// `getSizeWidth` and `getSizeHeight` of an element. `None` when it has not been laid out.
    pub fn size(&self, uid: Uuid) -> Option<Vec2> {
        self.nodes.get(&uid).map(|measured| measured.size)
    }

    /// Forget whatever is no longer in the graph.
    pub fn prune(&mut self, graph: &GraphModel) {
        self.nodes.retain(|uid, _| graph.element(*uid).is_some());
        self.ports.retain(|port, _| graph.port(port).is_some());
    }
}

/// A graph as it is on the canvas now.
#[derive(Clone, Copy)]
pub struct Scene<'a> {
    /// The graph.
    pub graph: &'a GraphModel,
    /// How large its nodes are.
    pub measures: &'a Measures,
    /// `getWireRouteStyle`.
    pub style: WireRouteStyle,
    /// What is being dragged, and how far it is from where the graph has it.
    pub moving: Option<(&'a [Uuid], Vec2)>,
    /// The placemat an edge of is being dragged, and the box it has for now.
    pub resizing: Option<(Uuid, Area)>,
}

impl<'a> Scene<'a> {
    /// The graph as it is, with nothing dragged.
    pub fn new(graph: &'a GraphModel, measures: &'a Measures, style: WireRouteStyle) -> Self {
        Self {
            graph,
            measures,
            style,
            moving: None,
            resizing: None,
        }
    }

    /// The corner of an element that is somewhere by itself.
    fn corner(&self, uid: Uuid) -> Option<Vec2> {
        let dragged = self.moving.filter(|(moving, _)| moving.contains(&uid));
        let offset = dragged.map_or(Vec2::ZERO, |(_, offset)| offset);
        Some(self.graph.position(uid)? + offset)
    }

    /// `contentRectOf` — the box of a node, a block, a placemat, a note or a reroute point. `None` for
    /// anything else, and for a node that has not been laid out.
    pub fn area(&self, uid: Uuid) -> Option<Area> {
        let measured = self.measures.nodes.get(&uid);
        let (corner, size) = match self.graph.element(uid)? {
            ElementRef::Node(node) => {
                let measured = measured?;
                let own = self.corner(node.kind.context().unwrap_or(uid))?;
                (own + measured.offset, measured.size)
            }
            ElementRef::Placemat(mat) => {
                if let Some((_, area)) = self.resizing.filter(|(resized, _)| *resized == uid) {
                    return Some(area);
                }
                let size = measured.map_or(mat.size, |measured| measured.size);
                (self.corner(uid)?, size)
            }
            ElementRef::StickyNote(note) => {
                let own = if note.collapsed {
                    note.size.with_y(NOTE_HEADER_HEIGHT)
                } else {
                    note.size
                };
                let size = measured.map_or(own, |measured| measured.size);
                (self.corner(uid)?, size)
            }
            ElementRef::ReroutePoint(_) => (self.corner(uid)?, WireReroutePointModel::SIZE),
            _ => return None,
        };
        Some(Area::new(corner, size.max(Vec2::ZERO)))
    }

    /// The part of a placemat that it is dragged by.
    pub fn placemat_title(&self, uid: Uuid) -> Option<Area> {
        let area = self.area(uid)?;
        let bottom = area.max.y.min(area.min.y + PLACEMAT_TITLE_HEIGHT);
        Some(Area {
            max: Vec2::new(area.max.x, bottom),
            ..area
        })
    }

    /// `resolvePortEndpoint` — where the wires of a port end. On a collapsed node that is the end of its
    /// title.
    pub fn port_position(&self, port: &PortKey) -> Option<Vec2> {
        self.graph.port(port)?;
        let node = self.graph.node(port.node)?;
        let area = self.area(port.node)?;
        if !node.settings.collapsed {
            return Some(area.min + *self.measures.ports.get(port)?);
        }
        let x = match port.direction {
            PortDirection::Input => area.min.x,
            PortDirection::Output => area.max.x,
        };
        let title = self.measures.nodes.get(&port.node)?.title_height;
        Some(Vec2::new(x, area.min.y + title / 2.0))
    }

    /// A port, as the end of a wire.
    pub fn wire_end(&self, port: &PortKey) -> Option<WireEnd> {
        let is_in_block = self.graph.node(port.node)?.kind.context().is_some();
        Some(WireEnd {
            position: self.port_position(port)?,
            axis: self.graph.port(port)?.orientation,
            stub: if is_in_block {
                WireEnd::BLOCK_STUB
            } else {
                WireEnd::STUB
            },
        })
    }

    /// `resolveReroutePointAnchor` — the dot of a reroute point where wires arrive, and the one they
    /// leave from.
    pub fn dots(&self, point: Uuid) -> Option<[Vec2; 2]> {
        let model = self.graph.reroute_point(point)?;
        let dragged = self.corner(point)? - model.position;
        Some([model.input_anchor(), model.output_anchor()].map(|dot| dot + dragged))
    }

    /// The dots of every point up to `via`, in the order a wire goes through them.
    pub fn dots_up_to(&self, via: Option<Uuid>) -> Vec<[Vec2; 2]> {
        let chain = self.graph.reroute_chain(via).into_iter();
        chain.filter_map(|point| self.dots(point)).collect()
    }

    /// The line a wire is drawn along. `None` when there is no such wire, or one of its ends is nowhere.
    pub fn wire_path(&self, wire: Uuid) -> Option<WirePath> {
        let wire = self.graph.wire(wire)?;
        let (from, to) = (self.wire_end(&wire.from)?, self.wire_end(&wire.to)?);
        let dots = self.dots_up_to(wire.route_via);
        Some(WirePath::new(self.style, from, to, &dots))
    }

    /// `routeContentPositions` — the two ports of a wire and the middles of the points between them, for
    /// [`insert_index`](super::wire::insert_index).
    pub fn wire_way(&self, wire: Uuid) -> Option<Vec<Vec2>> {
        let model = self.graph.wire(wire)?;
        let (from, to) = (
            self.port_position(&model.from)?,
            self.port_position(&model.to)?,
        );
        let dots = self.dots_up_to(model.route_via).into_iter();
        let middles = dots.map(|[arrival, departure]| arrival.midpoint(departure));
        let ends = |end| std::iter::once(end);
        Some(ends(from).chain(middles).chain(ends(to)).collect())
    }

    /// Everything that has a box and is not in something else, from the back to the front as a graph
    /// that was just loaded has it: placemats, reroute points, nodes and notes.
    pub fn boxes(&self) -> impl Iterator<Item = Uuid> + use<'a> {
        let graph = self.graph;
        let mats = graph.placemats().map(|mat| mat.uid);
        let points = graph.reroute_points().map(|point| point.uid);
        let nodes = graph.nodes().map(|node| node.uid);
        let notes = graph.sticky_notes().map(|note| note.uid);
        mats.chain(points).chain(nodes).chain(notes)
    }

    /// The box around these elements, wires included. `None` when none of them is anywhere.
    pub fn extent(&self, elements: impl IntoIterator<Item = Uuid>) -> Option<Area> {
        let of = |uid| {
            let area = self.area(uid);
            area.or_else(|| self.wire_path(uid).map(|path| path.bounds()))
        };
        elements.into_iter().filter_map(of).reduce(Area::union)
    }

    /// `canBeRegionSelected` — whether a box drawn there selects an element.
    ///
    /// A placemat has to be all in it, or selecting the nodes on one would take it along. A wire is not
    /// taken when only one of its nodes is: the box went for that.
    pub fn is_selected_by(&self, uid: Uuid, region: Area) -> bool {
        if !self.graph.capabilities(uid).has(Capabilities::SELECTABLE) {
            return false;
        }
        match self.graph.element(uid) {
            Some(ElementRef::Wire(wire)) => {
                let is_in = |port: &PortKey| self.is_selected_by(port.node, region);
                match (is_in(&wire.from), is_in(&wire.to)) {
                    (true, true) => true,
                    (false, false) => {
                        let path = self.wire_path(uid);
                        path.is_some_and(|path| path.overlaps(region))
                    }
                    _ => false,
                }
            }
            Some(ElementRef::Placemat(_)) => self.area(uid).is_some_and(|area| region.covers(area)),
            Some(_) => self.area(uid).is_some_and(|area| area.overlaps(region)),
            None => false,
        }
    }

    /// Whether a port is there to be seen and wired: not a part of one that is folded, nor on a node
    /// that is collapsed.
    pub fn is_port_shown(&self, port: &PortKey) -> bool {
        let is_open = |uid| {
            let node = self.graph.node(uid);
            node.is_some_and(|node| !node.settings.collapsed)
        };
        let visible = self.graph.visible_ports(port.node, port.direction);
        is_open(port.node) && visible.iter().any(|other| other.key == *port)
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{NODE_SIZE, graph, input, measure, node, output, pair};
    use super::*;

    fn scene<'a>(graph: &'a GraphModel, measures: &'a Measures) -> Scene<'a> {
        Scene::new(graph, measures, WireRouteStyle::Straight)
    }

    #[test]
    fn a_wire_runs_from_connector_to_connector() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let measures = measure(&graph);
        let scene = scene(&graph, &measures);
        let ends = [Vec2::new(100.0, 25.0), Vec2::new(300.0, 25.0)];
        assert_eq!(scene.wire_path(wire).unwrap().points(), ends);
        assert_eq!(scene.port_position(&output(first, "out")), Some(ends[0]));
        assert_eq!(
            scene.area(second),
            Some(Area::new(Vec2::new(300.0, 0.0), NODE_SIZE))
        );
    }

    #[test]
    fn what_is_dragged_takes_its_wires_along() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let point = graph
            .insert_reroute_point(wire, 0, Vec2::new(188.0, 94.0))
            .unwrap();
        let measures = measure(&graph);
        let dragged = [second, point];
        let scene = Scene {
            moving: Some((&dragged, Vec2::new(10.0, 20.0))),
            ..scene(&graph, &measures)
        };
        let points = [(100.0, 25.0), (203.5, 120.0), (216.5, 120.0), (310.0, 45.0)];
        assert_eq!(
            scene.wire_path(wire).unwrap().points(),
            points.map(Vec2::from)
        );
        assert_eq!(scene.area(first).unwrap().min, Vec2::ZERO);
        assert_eq!(
            graph.position(second),
            Some(Vec2::new(300.0, 0.0)),
            "the graph does not know"
        );
    }

    #[test]
    fn a_wire_to_a_node_that_is_gone_is_nowhere() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let mut measures = measure(&graph);
        // Not laid out yet.
        measures.nodes.remove(&second);
        assert!(scene(&graph, &measures).wire_path(wire).is_none());

        let measures = measure(&graph);
        graph.delete_elements(&[second]);
        let scene = scene(&graph, &measures);
        assert!(scene.wire_path(wire).is_none() && scene.wire_way(wire).is_none());
        assert!(
            scene.port_position(&input(second, "a")).is_none(),
            "though it was measured"
        );
        assert!(scene.area(second).is_none());
        assert_eq!(scene.extent([first, second, wire]), scene.area(first));

        let mut measures = measures.clone();
        measures.prune(&graph);
        assert_eq!((measures.nodes.len(), measures.ports.len()), (1, 3));
    }

    #[test]
    fn a_collapsed_node_has_its_wires_at_its_title() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        for node in [first, second] {
            graph.edit_node(node, |node| node.collapsed = true);
        }
        let measures = measure(&graph);
        let scene = scene(&graph, &measures);
        let ends = [Vec2::new(100.0, 10.0), Vec2::new(300.0, 10.0)];
        assert_eq!(scene.wire_path(wire).unwrap().points(), ends);
        assert!(!scene.is_port_shown(&output(first, "out")));
    }

    #[test]
    fn a_block_is_where_its_context_is() {
        let mut graph = graph();
        let context = node(&mut graph, "Pass", 500.0, 100.0);
        let block = graph.insert_block(context, "Blend", None).unwrap();
        let measures = measure(&graph);
        let dragged = [context];
        let scene = Scene {
            moving: Some((&dragged, Vec2::new(-100.0, 0.0))),
            ..scene(&graph, &measures)
        };
        assert_eq!(scene.area(block).unwrap().min, Vec2::new(410.0, 120.0));
        let end = scene.wire_end(&input(block, "b")).unwrap();
        assert_eq!((end.position, end.stub), (Vec2::new(410.0, 155.0), 20.0));
    }

    #[test]
    fn a_region_takes_what_it_went_for() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let mat = graph.create_placemat("Mat", Vec2::splat(-20.0), Vec2::new(200.0, 150.0));
        let measures = measure(&graph);
        let scene = scene(&graph, &measures);
        let taken = |x: f32, y: f32, width: f32, height: f32| {
            let region = Area::new(Vec2::new(x, y), Vec2::new(width, height));
            [first, second, wire, mat].map(|uid| scene.is_selected_by(uid, region))
        };
        assert_eq!(taken(-5.0, -5.0, 50.0, 50.0), [true, false, false, false]);
        assert_eq!(taken(50.0, 0.0, 300.0, 50.0), [true, true, true, false]);
        assert_eq!(taken(150.0, 0.0, 100.0, 50.0), [false, false, true, false]);
        assert_eq!(taken(-50.0, -50.0, 900.0, 900.0), [true; 4]);
        assert_eq!(taken(0.0, 60.0, 900.0, 10.0), [false; 4]);
    }
}
