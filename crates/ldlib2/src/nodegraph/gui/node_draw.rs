//! The half of `NodeElement` that draws, and with it that of everything else that has a box.
//!
//! [`GraphView::draw`] says where the nodes, placemats and notes go. [`GraphView::draw_all`] is that
//! list with what they look like in place of each: the items of its [`NodeLayout`], moved and zoomed to
//! where the [`Scene`](super::scene::Scene) has it, and then what depends on the moment. That is how
//! connected a connector looks while a wire is held over it, and the line around what is selected or
//! under the pointer.
//!
//! An element nobody laid out stays a [`DrawItem::Element`], for whoever draws such nodes in a way of
//! their own.
//!
//! # From afar
//!
//! As in Java, where it saves the most of all: below [full detail](GraphViewLod::Full) a node is two
//! boxes, the body and its title in the colour of the node, and no text, port or block.
//!
//! **Deviation.** The line around an element is one unit of the screen wide at any zoom, as it is on
//! the map.

use glam::Vec2;
use uuid::Uuid;

use super::area::Area;
use super::canvas::{GraphView, Hit, WireTarget};
use super::draw::{BLUE, DrawItem, node_color};
use super::node::{NodeLayout, blocks_of, picture};
use super::paper::{mat_items, note_items};
use crate::gui::texture::Icons;
use crate::gui::ui::elements::Toolkit;
use crate::gui::ui::elements::graph_view::GraphViewLod;
use crate::nodegraph::graph::{ElementRef, GraphModel};
use crate::nodegraph::node::NodeModel;

/// `HIGHLIGHT_TINT` — around the other nodes of a variable or a portal that is selected.
const HIGHLIGHT_COLOR: i32 = 0xDDFF_AF00_u32 as i32;
/// `HOVER_TINT`.
const HOVER_COLOR: i32 = 0xAAFF_FFFF_u32 as i32;
/// `getLodBodyColor`.
const LOD_BODY_COLOR: i32 = 0xFF38_3838_u32 as i32;
/// `createDraggingOverlay`: `ColorPattern.T_WHITE`.
const DROP_COLOR: i32 = 0x88FF_FFFF_u32 as i32;
/// Half of a connector.
const DOT_REACH: f32 = 4.5;

/// What everything on the canvas is drawn with.
struct Now<'a> {
    view: &'a GraphView,
    graph: &'a GraphModel,
    kit: &'a Toolkit,
    hovered: Option<Hit>,
}

impl GraphView {
    /// `drawContents`, with all that is on it — [`draw`](Self::draw), and the nodes, placemats and
    /// notes in it opened up. For the nodes that takes [`lay_out`](Self::lay_out) first.
    pub fn draw_all(&self, graph: &GraphModel, kit: &Toolkit) -> Vec<DrawItem> {
        let now = Now {
            view: self,
            graph,
            kit,
            hovered: self.hovered(graph),
        };
        let mut items = Vec::new();
        for item in self.draw(graph) {
            now.open(item, &mut items);
        }
        if let Some((_, line)) = self.dragged_block(graph) {
            let area = Area {
                min: self.viewport.to_screen(line.min),
                max: self.viewport.to_screen(line.max),
            };
            let color = DROP_COLOR;
            items.push(DrawItem::Fill { area, color });
        }
        items
    }

    /// `shouldBeHighlighted` — whether something that is selected stands for the same variable or
    /// portal.
    fn is_highlighted(&self, graph: &GraphModel, node: &NodeModel) -> bool {
        let selected = self.selection().iter();
        let mut others = selected.filter_map(|uid| graph.node(*uid)?.kind.declaration());
        let declaration = node.kind.declaration();
        declaration.is_some_and(|own| others.any(|other| other == own))
    }
}

impl Now<'_> {
    fn open(&self, item: DrawItem, items: &mut Vec<DrawItem>) {
        let DrawItem::Element {
            uid,
            area,
            scale,
            lod,
            is_selected,
            is_hovered,
        } = item
        else {
            return items.push(item);
        };
        let size = area.size() / scale;
        let paper = match self.graph.element(uid) {
            Some(ElementRef::Node(node)) => {
                let Some(layout) = self.view.layout(uid) else {
                    return items.push(item);
                };
                if lod == GraphViewLod::Full {
                    self.add_node(node, layout, area.min, scale, items);
                } else {
                    self.add_outline(uid, layout, area, scale, items);
                }
                // Among its blocks a context is not what is pointed at.
                let is_hovered = is_hovered && !self.is_among_blocks(layout, area.min, scale);
                return self.add_edge(node, area, is_selected, is_hovered, items);
            }
            Some(ElementRef::Placemat(mat)) => mat_items(self.kit, mat, size),
            Some(ElementRef::StickyNote(note)) => note_items(self.kit, note, size, lod),
            _ => return items.push(item),
        };
        items.extend(paper.into_iter().map(|part| part.placed(area.min, scale)));
        if let Some(color) = edge_color(is_selected, false, is_hovered) {
            items.push(DrawItem::Border { area, color });
        }
    }

    fn is_among_blocks(&self, layout: &NodeLayout, corner: Vec2, scale: f32) -> bool {
        let pointer = self.view.pointer();
        pointer.is_some_and(|at| layout.blocks.contains((at - corner) / scale))
    }

    /// `drawBackgroundTexture` and `drawBackgroundAdditional`, from afar.
    fn add_outline(
        &self,
        uid: Uuid,
        layout: &NodeLayout,
        area: Area,
        scale: f32,
        items: &mut Vec<DrawItem>,
    ) {
        items.push(DrawItem::Fill {
            area,
            color: LOD_BODY_COLOR,
        });
        let title = DrawItem::Fill {
            area: layout.title,
            color: node_color(self.graph, uid),
        };
        items.push(title.placed(area.min, scale));
    }

    /// A node or a block from up close, and then the blocks in it.
    fn add_node(
        &self,
        node: &NodeModel,
        layout: &NodeLayout,
        corner: Vec2,
        scale: f32,
        items: &mut Vec<DrawItem>,
    ) {
        let place = |item: &DrawItem| item.clone().placed(corner, scale);
        items.extend(layout.items.iter().map(place));
        let target = self.view.wire_drag();
        let target = target.and_then(|(drag, _)| drag.target.as_ref());
        for spot in &layout.ports {
            let will_connect = matches!(target, Some(WireTarget::Port(port)) if *port == spot.port);
            let icon = spot.connector.icon(spot.is_connected || will_connect);
            let mut icon = Icons::get(icon).unwrap_or_default();
            icon.color = Some(spot.color);
            let area = Area {
                min: spot.center,
                max: spot.center,
            };
            items.push(picture(area.grown(DOT_REACH), icon).placed(corner, scale));
        }
        for block in blocks_of(self.graph, node) {
            let uid = block.uid;
            let Some(inner) = self.view.layout(uid) else {
                continue;
            };
            let corner = corner + inner.offset * scale;
            self.add_node(block, inner, corner, scale, items);
            let is_hovered = self
                .hovered
                .as_ref()
                .is_some_and(|hit| hit.element() == uid);
            let is_selected = self.view.is_selected(self.graph, uid);
            let area = Area::new(corner, inner.size * scale);
            self.add_edge(block, area, is_selected, is_hovered, items);
        }
    }

    /// `drawBackgroundOverlay`.
    fn add_edge(
        &self,
        node: &NodeModel,
        area: Area,
        is_selected: bool,
        is_hovered: bool,
        items: &mut Vec<DrawItem>,
    ) {
        let is_highlighted = self.view.is_highlighted(self.graph, node);
        if let Some(color) = edge_color(is_selected, is_highlighted, is_hovered) {
            items.push(DrawItem::Border { area, color });
        }
    }
}

/// The line around an element, by the first of these that holds.
fn edge_color(is_selected: bool, is_highlighted: bool, is_hovered: bool) -> Option<i32> {
    let colors = [
        (is_selected, BLUE),
        (is_highlighted, HIGHLIGHT_COLOR),
        (is_hovered, HOVER_COLOR),
    ];
    let color = colors.into_iter().find(|(is_so, _)| *is_so);
    color.map(|(_, color)| color)
}
