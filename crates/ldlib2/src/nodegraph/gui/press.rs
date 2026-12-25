//! What a press on a node, a placemat or a note does, beyond selecting and moving it: the listeners of
//! `CollapsibleNodeTitleElement`, `NodePreviewElement`, `BlockListContainerElement`,
//! `BlockNodeElement`, `SubgraphNodeElement` and `StickyNoteElement`, and the half of `Blackboard` that
//! drops a variable.
//!
//! The canvas has one hit test, [`GraphView::hit_test`], that says which element is there. This goes on
//! from there, to the [`NodePart`] that is. In Java every part is an element that listens for itself,
//! and whether the node behind it hears of a press as well is up to each. Here it always does: a press
//! on an arrow selects the node, too, and it is let go without having moved before the arrow does
//! anything.
//!
//! What only the graph is needed for is done. What takes a widget is a [`Request`].
//!
//! # Deviations
//!
//! - Folding a node, a note or a preview can be undone. In Java it goes around the commands. For a
//!   graph that is only shown that is still so, for folding something is a way to look at it.
//! - A block that is dropped where it was, or outside of its siblings, stays, as in Java, but it is
//!   dragged from the first pixel on, and not once the pointer has left it.
//! - A dropped variable never asks whether to *Get* or to *Set*. Java does where a graph overrides
//!   `createVariableSetterItem`, which answers null by default, and [`Graph`](crate::nodegraph::Graph)
//!   has no such method.

use glam::Vec2;
use uuid::Uuid;

use super::area::Area;
use super::canvas::{GraphView, Hit, Request};
use super::command::{Command, CommandError, Connection, LooseEnd, NewNode, NodeSource};
use super::node::{NodePart, ValuePlace};
use super::paper::note_part;
use crate::gui::ui::elements::graph_view::GraphViewLod;
use crate::nodegraph::element::Capabilities;
use crate::nodegraph::graph::{ElementRef, GraphModel};
use crate::nodegraph::node::NodeKind;
use crate::nodegraph::port::{PortCapacity, PortDirection, PortKey};
use crate::nodegraph::variable::ModifierFlags;

/// What folding is called in the undo menu.
const FOLD: &str = "graph.toggle_collapse";
/// How high the line is that shows where a block goes.
const DROP_LINE: f32 = 1.0;

impl GraphView {
    /// The part that is `at` that place on screen, and the node, block, note or placemat it is on.
    /// `None` where a press only means the element, and from afar, where nothing can be told apart.
    pub fn part_at(&self, graph: &GraphModel, at: Vec2) -> Option<(Uuid, NodePart)> {
        let Some(Hit::Element(uid)) = self.hit_test(graph, at) else {
            return None;
        };
        let area = self.scene(graph).area(uid)?;
        let local = self.viewport.to_canvas(at) - area.min;
        let is_near = self.viewport.lod() == GraphViewLod::Full;
        let part = match graph.element(uid)? {
            ElementRef::Node(_) if is_near => {
                let parts = &self.layout(uid)?.parts;
                let part = parts.iter().rev().find(|(_, area)| area.contains(local));
                part.map(|(part, _)| part.clone())
            }
            ElementRef::StickyNote(note) if is_near => note_part(note, area.size(), local),
            // Only its title is hit at all.
            ElementRef::Placemat(_) => Some(NodePart::Title),
            _ => None,
        };
        Some((uid, part?))
    }

    /// `getTooltips` of what is under the pointer: a port, or the title of a node.
    pub fn tooltips(&self, graph: &GraphModel) -> Option<Vec<String>> {
        if let Some(Hit::Port(port)) = self.hovered(graph) {
            return Some(graph.port_tooltips(graph.port(&port)?));
        }
        let (node, part) = self.part_at(graph, self.pointer()?)?;
        let is_title = part == NodePart::Title && graph.node(node).is_some();
        is_title.then(|| graph.title_tooltips(node))
    }

    /// The left button went down and up on `target`, `at` that place.
    pub(super) fn press_part(
        &mut self,
        graph: &mut GraphModel,
        target: Uuid,
        at: Vec2,
    ) -> Result<(), CommandError> {
        let part = self.part_at(graph, at).filter(|(uid, _)| *uid == target);
        match part.map(|(_, part)| part) {
            Some(NodePart::Fold) => self.fold(graph, target),
            Some(NodePart::FoldPreview) => self.look(graph, |graph| {
                graph.edit_node(target, |node| {
                    node.preview_expanded = !node.preview_expanded;
                });
            }),
            Some(NodePart::AddBlock) => {
                self.request(Request::BlockLibrary(target));
                Ok(())
            }
            Some(NodePart::Value(place)) => self.press_value(graph, place),
            Some(NodePart::Title) | None => Ok(()),
        }
    }

    /// `setCollapsed` of a node, and `onHeaderClick` of a note.
    fn fold(&mut self, graph: &mut GraphModel, uid: Uuid) -> Result<(), CommandError> {
        let Some(node) = graph.node(uid).filter(|_| !self.read_only) else {
            return self.look(graph, |graph| {
                graph.edit_node(uid, |node| node.collapsed = !node.collapsed);
                graph.edit_sticky_note(uid, |note| note.collapsed = !note.collapsed);
            });
        };
        let command = Command::SetCollapsed {
            nodes: vec![uid],
            collapsed: !node.settings.collapsed,
        };
        self.dispatch(graph, command).map(drop)
    }

    /// Changes something about how the graph is shown, which may also be done where it is only that.
    fn look(
        &mut self,
        graph: &mut GraphModel,
        change: impl FnOnce(&mut GraphModel),
    ) -> Result<(), CommandError> {
        if self.read_only {
            change(graph);
            return Ok(());
        }
        self.edit(graph, FOLD, |graph| {
            change(graph);
            Ok(())
        })
    }

    /// A box is ticked, and for anything else somebody is asked for an editor.
    fn press_value(
        &mut self,
        graph: &mut GraphModel,
        place: ValuePlace,
    ) -> Result<(), CommandError> {
        if self.read_only {
            return Ok(());
        }
        let is_on = place.read(graph).and_then(|value| value.as_bool());
        match is_on {
            Some(is_on) => self.write_value(graph, &place, &(!is_on).into()),
            None => {
                self.request(Request::EditValue(place));
                Ok(())
            }
        }
    }

    /// `startInlineRename` and `enterSubgraph` — what a double click on something does that is no wire.
    /// False when that is nothing.
    pub(super) fn open_part(&mut self, graph: &GraphModel, target: Uuid, at: Vec2) -> bool {
        let part = self.part_at(graph, at).filter(|(uid, _)| *uid == target);
        let part = part.map(|(_, part)| part);
        let can_rename = graph.capabilities(target).has(Capabilities::RENAMABLE);
        let is_graph = graph.node(target).is_some_and(|node| {
            let is_free = matches!(part, None | Some(NodePart::Title));
            is_free && matches!(node.kind, NodeKind::Subgraph { .. })
        });
        let request = if part == Some(NodePart::Title) && can_rename && !self.read_only {
            Request::Rename(target)
        } else if is_graph {
            Request::Enter(target)
        } else {
            return false;
        };
        self.request(request);
        true
    }

    /// `BlockNodeElement`'s `DRAG_PERFORM` — which place among its siblings a block goes to when it is
    /// let go `at` that place on screen, and the line on the canvas that shows it. `None` when it is
    /// over no other block of its context, or would stay where it is.
    pub fn block_drop(&self, graph: &GraphModel, block: Uuid, at: Vec2) -> Option<(usize, Area)> {
        let context = graph.node(block)?.kind.context()?;
        let blocks = graph.node(context)?.kind.blocks();
        let (at, scene) = (self.viewport.to_canvas(at), self.scene(graph));
        let is_at = |uid: &Uuid| scene.area(*uid).is_some_and(|area| area.contains(at));
        let target = blocks.iter().position(is_at)?;
        let from = blocks.iter().position(|uid| *uid == block)?;
        let area = scene.area(blocks[target])?;
        // The upper half is before it, and the lower one after.
        let is_after = at.y > area.center().y;
        let before = target + usize::from(is_after);
        // It is taken out first, and what was below it moves up.
        let index = before - usize::from(from < before);
        if target == from || index == from {
            return None;
        }
        let y = if is_after {
            area.max.y
        } else {
            area.min.y - DROP_LINE
        };
        let line = Area::new(
            Vec2::new(area.min.x, y),
            Vec2::new(area.size().x, DROP_LINE),
        );
        Some((index, line))
    }

    /// `canAcceptDroppedVariable` — whether a node for that variable, dropped on a port, is connected
    /// to it.
    fn takes_variable(&self, graph: &GraphModel, port: &PortKey, variable: Uuid) -> bool {
        let (Some(port), Some(variable)) = (graph.port(port), graph.variable(variable)) else {
            return false;
        };
        let is_input = port.key.direction == PortDirection::Input;
        let is_right_side = match variable.modifiers {
            ModifierFlags::None | ModifierFlags::Read => is_input,
            ModifierFlags::Write | ModifierFlags::ReadWrite => !is_input,
        };
        port.capacity() != PortCapacity::None
            && port.data_type == variable.data_type
            && is_right_side
    }

    /// `onDragVariablesIntoGraph` — a variable was dropped `at` that place on screen, and gets a node
    /// there, connected to the port it was dropped on if that takes it.
    pub fn drop_variable(
        &mut self,
        graph: &mut GraphModel,
        variable: Uuid,
        at: Vec2,
    ) -> Result<(), CommandError> {
        if !self.viewport.area.contains(at) {
            return Err(CommandError::Refused);
        }
        let connection = match self.hit_test(graph, at) {
            Some(Hit::Port(port)) if self.takes_variable(graph, &port, variable) => {
                Connection::To {
                    end: LooseEnd::of_port(port),
                    port: None,
                }
            }
            _ => Connection::None,
        };
        let node = NewNode {
            source: NodeSource::Variable(variable),
            position: self.snap_point(self.viewport.to_canvas(at)),
            connection,
        };
        self.dispatch(graph, Command::CreateNodes(vec![node]))
            .map(drop)
    }
}
