//! `GraphView` — what the canvas is showing and what the user is in the middle of.
//!
//! # What the 112 KB were
//!
//! Java's class is the largest of the package because four things are in it, and only one of them is the
//! canvas:
//!
//! 1. **A second copy of the graph, made of widgets**, and what it takes to keep the two the same. Two
//!    maps from models to elements, one of dependencies between them, a pipeline of updates with a batch
//!    mode, four layers, a change set, visitors, and the methods that create, register, add, remove and
//!    look up. It is the larger part of the class, and all of it is gone. Wires, reroute points and
//!    guides are worked out from the graph when they are asked for, see [`Scene`], and nodes from what the
//!    graph is now, see [`node`](super::node). All that the canvas needs of those is in [`Measures`]. Whoever
//!    keeps something of a graph is told what changed by [`GraphView::take_refresh`].
//! 2. **Building the frame around it**: buttons, tooltips, the panels, the footer with what is wrong. That
//!    is a stylesheet and a tree of elements for whoever has the editor. The rules in there that decide
//!    something are [`panels`](super::panels), [`menu`](super::menu) and [`GraphModel::diagnostics`].
//! 3. **What the user is doing.** In Java it is spread over what the drag handler holds, three flags, a
//!    rectangle, a list of guides, and a `WireDragHelper` in every port with ten fields of its own.
//!    Only one of these can go on at a time, and here that is one enum, `Gesture`. A gesture that is
//!    over leaves nothing behind to be reset.
//! 4. **Decisions**: where a drag snaps to, what a click selects, what is moved along, what a paste lands
//!    on, what is allowed while the graph is only shown. They are Java's, one method each.
//!
//! # The view does not have the graph
//!
//! Every method that needs it is given it. A graph inside of another one belongs to that, and is only
//! reached through [`edit_local_subgraph`](GraphModel::edit_local_subgraph), so a view that kept a
//! reference could never show one. It also means that the graph may have changed since the last call. What
//! the view remembers of it are uids, and those that lead nowhere are dropped first thing.
//!
//! Input comes in as Java's events have it: positions on screen, the button, the modifiers. What takes a
//! widget that is not part of this comes out as a [`Request`].
//!
//! # What was dropped
//!
//! - Batches of selection changes. They are for elements that are told of each, and nobody is. Whoever
//!   wants to know compares [`GraphView::selection`], as [`GraphCanvas`](super::element::GraphCanvas)
//!   does.
//! - `isMenuOpen` and `getLayer`: a menu and a layer are elements.
//! - `moveWires`, whose body is empty, and with it the original wire of a drag, which nobody sets.
//!
//! # Deviations
//!
//! - **A wire dropped outside of the canvas is dropped.** Java opens the library there. A node or a
//!   selection box that leaves it goes on, as in Java.
//! - `save` is not answered to. In Java the view claims it to pass it on to the editor around it, which
//!   gets it by itself when nobody claims it.
//! - Undo keeps what is selected and still there. In Java it is all deselected.
//! - What is made for a wire that was dropped is put on the grid, as everything else is that is made.
//! - `frame_selection` shows the selection. In Java it shows everything.
//! - What a drag has hold of stays under the pointer when the canvas is zoomed meanwhile. In Java it
//!   jumps, and what was seen last is not what is done.
//! - Only what can be copied by itself is, and only that is cut. In Java cutting a wire or a block
//!   empties the clipboard and deletes it, and a block in the selection has a paste land elsewhere.
//! - A click with ctrl takes a wire out of the selection, too, and works while the graph is read only.

use std::collections::HashMap;
use std::rc::Rc;

use glam::Vec2;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::area::Area;
use super::command::{
    Command, CommandError, Connection, LooseEnd, NewNode, NodeSource, Outcome, PortalCut,
};
use super::history::History;
use super::node::{NodeLayout, NodeLook, ValuePlace};
use super::node_preview::PreviewMaker;
use super::preferences::Preferences;
use super::scene::{Measures, PLACEMAT_TITLE_HEIGHT, Scene};
use super::snap::{Reach, SnapGuide, SnapResult, SnapSettings, round_to, snap};
use super::viewport::Viewport;
use super::wire::insert_index;
use crate::gui::ui::elements::Game;
use crate::gui::ui::elements::graph_view::GraphViewLod;
use crate::gui::ui::util::{DragResize, ResizeHandle};
use crate::gui::ui::widget::Modifiers;
use crate::nodegraph::element::{Capabilities, ElementId};
use crate::nodegraph::graph::{ElementRef, GraphChangeDescription, GraphModel};
use crate::nodegraph::node::SubgraphTarget;
use crate::nodegraph::port::PortKey;
use crate::nodegraph::types::TypeHandle;
use crate::nodegraph::wire::{WireReroutePointModel, WireSide};

/// `elementSnapThreshold` and `elementSnapRange`, on screen.
const SNAP_REACH: Reach = Reach {
    threshold: 7.0,
    range: 600.0,
};
/// `WireDragHelper.DISTANCE_THRESHOLD` — a wire that was not pulled further than this was a click.
const LEAST_WIRE: f32 = 10.0;
/// Half of the width of a connector.
const CONNECTOR_REACH: f32 = 4.5;
/// `fitGraphChildren` — the room around what is shown, and the least it is zoomed to.
const FIT_PADDING: f32 = 15.0;
const FIT_LEAST_SCALE: f32 = 0.1;
/// Where a copy goes when there is no pointer to go by.
const PASTE_OFFSET: Vec2 = Vec2::splat(50.0);
/// `GLFW_KEY_DELETE`.
const KEY_DELETE: i32 = 261;

const LEFT: i32 = 0;
const RIGHT: i32 = 1;
const MIDDLE: i32 = 2;

/// What is under the pointer.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    /// A node, a block, a wire, a note, the body of a reroute point or the title of a placemat. The rest
    /// of a placemat is canvas.
    Element(Uuid),
    /// The connector of a port.
    Port(PortKey),
    /// A dot of a reroute point: the one wires leave [`From`](WireSide::From), or the one they come to.
    Dot(Uuid, WireSide),
}

impl Hit {
    /// Which element that is, or is on.
    pub fn element(&self) -> Uuid {
        match self {
            Self::Element(uid) | Self::Dot(uid, _) => *uid,
            Self::Port(port) => port.node,
        }
    }
}

/// Something the canvas wants done that takes a widget it does not have.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// `createMenu` — open [`GraphView::menu`] at this place on screen.
    Menu(Vec2),
    /// `itemLibrary.show`, or `showWithNodesFitPort` when a wire was dropped there. Offer nodes, and give
    /// the one that is chosen to [`Command::CreateNodes`].
    Library {
        /// Where on the canvas the node is to be.
        position: Vec2,
        /// What to connect it to.
        end: Option<LooseEnd>,
    },
    /// `itemLibrary.showBlocksForContext` — offer the blocks this context takes.
    BlockLibrary(Uuid),
    /// `startInlineRenameFor` — let the user type a name, for [`Command::Rename`].
    Rename(Uuid),
    /// `openColorPopup` — let the user pick a colour, for [`Command::SetColor`].
    PickColor(Uuid),
    /// Let the user edit a value where it is, for [`GraphView::write_value`]. In Java its editor is a part of
    /// the node.
    EditValue(ValuePlace),
    /// `GraphEditorView.enterSubgraph` — show the graph this node stands for.
    Enter(Uuid),
    /// `notifyPasteSkipped` — say that these were left out.
    Skipped(Vec<String>),
    /// Say that something was not done, and why. Java writes a line into the log.
    Refused(CommandError),
}

/// What has to be drawn anew.
#[derive(Clone, Debug, PartialEq)]
pub enum Refresh {
    /// `rebuildGraphUI` — the graph was loaded, and everything is another.
    All,
    /// `updateGraphModelChanges` — only this. It may be nothing.
    Changes(GraphChangeDescription),
}

/// `CopiedElements` — what is on the clipboard. As text it can be pasted anywhere, also into another
/// graph.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CopiedElements {
    /// `tag` — see [`GraphModel::copy_elements`].
    #[serde(rename = "ldlib2:graph_elements")]
    pub elements: Value,
    /// `anchor` — the corner of what was copied, which is what lands at the pointer.
    #[serde(default)]
    pub anchor: Option<Vec2>,
}

/// Where a wire would end if it was dropped now.
#[derive(Clone, Debug, PartialEq)]
pub enum WireTarget {
    /// `getEndPort`.
    Port(PortKey),
    /// `getEndReroutePoint`.
    Point(Uuid),
}

/// `WireDragHelper` — a wire on the pointer.
///
/// Java shows two ghosts, one that follows the pointer and one that snaps to the port it is over. One
/// line does both.
#[derive(Clone, Debug, PartialEq)]
pub struct WireDrag {
    /// The end that is held.
    pub end: LooseEnd,
    /// What the pointer is over, if the wire may end there.
    pub target: Option<WireTarget>,
}

/// A button that is down.
#[derive(Clone, Copy)]
struct Press {
    button: i32,
    /// Where it went down on screen,
    screen: Vec2,
    /// and on the canvas. Zooming in the middle of a drag moves the one and not the other.
    canvas: Vec2,
}

/// What the user is in the middle of.
#[derive(Clone, Debug, Default)]
enum Gesture {
    #[default]
    None,
    /// `DragOffset`.
    Pan,
    /// `DragRegionSelection`.
    Region,
    /// `DragMove`. It is a click until the pointer moves.
    Move {
        /// `target`.
        target: Uuid,
        /// `targetWasSelected`.
        was_selected: bool,
        /// `movables`.
        elements: Vec<Uuid>,
        /// How far they are now, and what that lines them up with.
        snapped: SnapResult,
    },
    /// `isResizing` — an edge of a placemat.
    Resize {
        mat: Uuid,
        drag: DragResize,
        /// The box it has now.
        area: Area,
    },
    Wire(WireDrag),
}

/// `GraphCommandListener` — told of a command, and of the graph after it.
pub type CommandListener = Rc<dyn Fn(&Command, &GraphModel)>;
/// `commandInterceptor` — whether a command may be done to the graph as it is.
pub type CommandInterceptor = Rc<dyn Fn(&Command, &GraphModel) -> bool>;

/// `GraphView`, see [the module](self).
pub struct GraphView {
    /// `graphView` — which part of the canvas is seen.
    pub viewport: Viewport,
    /// How large the nodes are. Whoever draws them keeps it up to date, which is
    /// [`lay_out`](Self::lay_out) unless a host has nodes of its own.
    pub measures: Measures,
    /// What the nodes look like.
    pub node_look: NodeLook,
    /// `onBuildNodePreview` — makes the previews of the nodes that have one.
    pub previews: Option<PreviewMaker>,
    /// `currentPreferences`.
    pub preferences: Preferences,
    /// `CUSTOM_ID_TO_COLOR` — the colours of types that are not to have one of their own, see
    /// [`GraphView::type_color`].
    pub type_colors: HashMap<TypeHandle, i32>,
    /// `readOnly` — whether the graph is only shown. It can still be looked at, selected and copied.
    pub read_only: bool,
    /// `getRootPath` — the file the graph is in, so that it is not put into itself.
    pub own_path: Option<String>,
    /// `commandInterceptor` — asked before every command. False refuses it.
    pub interceptor: Option<CommandInterceptor>,
    /// `addCommandListener` — told of every command that was done. The view and the graph are in use
    /// while they are called.
    pub listeners: Vec<CommandListener>,
    pub(super) layouts: HashMap<Uuid, NodeLayout>,
    history: History,
    selection: Vec<Uuid>,
    /// `moveElementTop` — what was clicked on, the last of them last. They are before the others.
    raised: Vec<Uuid>,
    pointer: Option<Vec2>,
    pressed: Option<Press>,
    /// What the left button went down on last, and before that.
    last_pressed: [Option<Uuid>; 2],
    gesture: Gesture,
    requests: Vec<Request>,
    is_reloaded: bool,
    needs_fit: bool,
}

/// Loading and changing.
impl GraphView {
    /// `loadGraph` — a view of `graph`, which is not kept. Undo goes back to how it is now.
    pub fn new(graph: &GraphModel, preferences: Preferences) -> Self {
        Self {
            viewport: Viewport::default(),
            measures: Measures::default(),
            node_look: NodeLook::default(),
            previews: None,
            layouts: HashMap::new(),
            preferences,
            type_colors: HashMap::new(),
            read_only: false,
            own_path: None,
            interceptor: None,
            listeners: Vec::new(),
            history: History::new(graph),
            selection: Vec::new(),
            raised: Vec::new(),
            pointer: None,
            pressed: None,
            last_pressed: [None; 2],
            gesture: Gesture::None,
            requests: Vec::new(),
            is_reloaded: true,
            needs_fit: true,
        }
    }

    /// `dispatchCommand` — does it, as one step of undo. What it made on the canvas is selected.
    pub fn dispatch(
        &mut self,
        graph: &mut GraphModel,
        command: Command,
    ) -> Result<Outcome, CommandError> {
        let is_allowed = self.interceptor.as_ref();
        if !self.read_only && is_allowed.is_some_and(|allows| !allows(&command, graph)) {
            return Err(CommandError::Vetoed);
        }
        let measures = std::mem::take(&mut self.measures);
        let outcome = self.edit(graph, command.name(), |graph| {
            command.execute(graph, &measures)
        });
        self.measures = measures;
        self.measures.prune(graph);
        let outcome = outcome?;
        let made = outcome.created.iter().copied();
        let made: Vec<_> = made.filter(|uid| graph.position(*uid).is_some()).collect();
        if !made.is_empty() {
            self.selection = made;
        }
        if !outcome.skipped.is_empty() {
            let skipped = outcome.skipped.clone();
            self.requests.push(Request::Skipped(skipped));
        }
        for listener in &self.listeners {
            listener(&command, graph);
        }
        Ok(outcome)
    }

    /// An `IGraphCommand` of one's own — changes the graph as one step of undo, whose name is a
    /// translation key. When `edit` fails, nothing of it stays.
    pub fn edit<T>(
        &mut self,
        graph: &mut GraphModel,
        name: &str,
        edit: impl FnOnce(&mut GraphModel) -> Result<T, CommandError>,
    ) -> Result<T, CommandError> {
        if self.read_only {
            return Err(CommandError::ReadOnly);
        }
        let result = self.history.run(graph, name, edit);
        self.is_reloaded |= result.is_err();
        self.forget_what_is_gone(graph);
        result
    }

    /// `loadGraph`, for a graph that is another now: somebody has read it again. What was done before cannot be
    /// taken back, and what is looked at stays.
    pub fn reset(&mut self, graph: &GraphModel) {
        self.cancel();
        self.history = History::new(graph);
        self.after_loading(graph, true);
    }

    /// `historyStack` — for the names of its steps, and whether the graph is saved.
    pub fn history(&self) -> &History {
        &self.history
    }

    /// `notifySaved`.
    pub fn mark_saved(&mut self, graph: &mut GraphModel) {
        self.history.mark_saved(graph);
    }

    /// `historyStack.undo`. False when there is nothing to undo, or the graph is only shown.
    pub fn undo(&mut self, graph: &mut GraphModel) -> bool {
        let is_done = !self.read_only && self.history.undo(graph);
        self.after_loading(graph, is_done)
    }

    /// `historyStack.redo`.
    pub fn redo(&mut self, graph: &mut GraphModel) -> bool {
        let is_done = !self.read_only && self.history.redo(graph);
        self.after_loading(graph, is_done)
    }

    fn after_loading(&mut self, graph: &GraphModel, is_loaded: bool) -> bool {
        self.is_reloaded |= is_loaded;
        self.forget_what_is_gone(graph);
        is_loaded
    }

    /// `screenTick` — what happened to the graph since the last call, whoever did it.
    ///
    /// `GraphChangeset` is in here: something made and deleted again was never there, something new is
    /// not changed as well, and something deleted neither.
    pub fn take_refresh(&mut self, graph: &mut GraphModel) -> Refresh {
        let mut changes = graph.take_changes();
        self.forget_what_is_gone(graph);
        self.measures.prune(graph);
        if std::mem::take(&mut self.is_reloaded) {
            return Refresh::All;
        }
        let (new, deleted) = (&mut changes.new_models, &mut changes.deleted_models);
        changes
            .changed_models
            .retain(|id, _| !new.contains(id) && !deleted.contains(id));
        let is_passing: Vec<ElementId> = new.intersection(deleted).cloned().collect();
        for id in is_passing {
            new.remove(&id);
            deleted.remove(&id);
        }
        Refresh::Changes(changes)
    }

    /// What the canvas wants of whoever is around it, the first first.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    pub(super) fn request(&mut self, request: Request) {
        self.requests.push(request);
    }

    /// Drops whatever is no longer in the graph, and a gesture that was about it.
    fn forget_what_is_gone(&mut self, graph: &GraphModel) {
        let is_there = |uid: &Uuid| graph.element(*uid).is_some();
        self.selection.retain(is_there);
        self.raised.retain(is_there);
        let goes_on = match &mut self.gesture {
            Gesture::None | Gesture::Pan | Gesture::Region => true,
            Gesture::Move {
                target, elements, ..
            } => {
                elements.retain(is_there);
                is_there(target)
            }
            Gesture::Resize { mat, .. } => is_there(mat),
            Gesture::Wire(drag) => {
                let point = drag.end.point.is_none_or(|(point, _)| is_there(&point));
                point && graph.port(&drag.end.port).is_some()
            }
        };
        if !goes_on {
            self.cancel();
        }
    }
}

/// Looking.
impl GraphView {
    /// Where everything is now, what is being dragged included.
    pub fn scene<'a>(&'a self, graph: &'a GraphModel) -> Scene<'a> {
        let moving = match &self.gesture {
            Gesture::Move {
                elements, snapped, ..
            } => Some((elements.as_slice(), snapped.offset)),
            _ => None,
        };
        let resizing = match &self.gesture {
            Gesture::Resize { mat, area, .. } => Some((*mat, *area)),
            _ => None,
        };
        Scene {
            moving,
            resizing,
            ..Scene::new(graph, &self.measures, self.preferences.wire_style)
        }
    }

    /// Where the pointer is on screen, when it is on the canvas.
    pub fn pointer(&self) -> Option<Vec2> {
        self.pointer
    }

    /// The block that is being dragged to another place, as [`block_drop`](Self::block_drop) has it.
    pub(super) fn dragged_block(&self, graph: &GraphModel) -> Option<(usize, Area)> {
        let (Gesture::Move { target, .. }, Some(press), Some(at)) =
            (&self.gesture, self.pressed, self.pointer)
        else {
            return None;
        };
        let is_drag = !is_click(press.screen, at) && !self.read_only;
        is_drag
            .then(|| self.block_drop(graph, *target, at))
            .flatten()
    }

    /// Puts the canvas there on screen. The first time there is something to see, all of it is shown.
    pub fn set_area(&mut self, graph: &GraphModel, area: Area) {
        self.viewport.area = area;
        if !self.needs_fit || !area.size().cmpgt(Vec2::ZERO).all() {
            return;
        }
        // Until all nodes have been laid out it would only be a part.
        let mut nodes = graph.nodes();
        self.needs_fit = !nodes.all(|node| self.measures.size(node.uid).is_some());
        if !self.needs_fit {
            self.frame_all(graph);
        }
    }

    /// `fitGraphChildren`. False when there is nothing to show.
    pub fn frame_all(&mut self, graph: &GraphModel) -> bool {
        let scene = self.scene(graph);
        let wires = graph.wires().map(|wire| wire.uid);
        let extent = scene.extent(scene.boxes().chain(wires));
        self.frame(extent)
    }

    /// `graph.frame_selection`. False when nothing is selected.
    pub fn frame_selection(&mut self, graph: &GraphModel) -> bool {
        let extent = self.scene(graph).extent(self.selection.iter().copied());
        self.frame(extent)
    }

    fn frame(&mut self, extent: Option<Area>) -> bool {
        if let Some(extent) = extent {
            self.viewport
                .fit(extent.grown(FIT_PADDING), FIT_LEAST_SCALE);
        }
        extent.is_some()
    }

    /// The elements with a box from the back to the front: placemats, reroute points, nodes and notes,
    /// and among each those last that were clicked on last. Wires are after the placemats.
    pub fn stacked(&self, graph: &GraphModel) -> Vec<Uuid> {
        let layer = |uid: &Uuid| match graph.element(*uid) {
            Some(ElementRef::Placemat(_)) => 0,
            Some(ElementRef::ReroutePoint(_)) => 1,
            Some(ElementRef::Node(_)) => 2,
            _ => 3,
        };
        let raised = |uid: &Uuid| self.raised.iter().position(|other| other == uid);
        let mut stacked: Vec<_> = self.scene(graph).boxes().collect();
        stacked.sort_by_key(|uid| (layer(uid), raised(uid)));
        stacked
    }

    /// What is at that place on screen, the frontmost. Only what is drawn: no wires where a node is a
    /// box, and connectors only in [full detail](GraphViewLod::Full).
    pub fn hit_test(&self, graph: &GraphModel, at: Vec2) -> Option<Hit> {
        if !self.viewport.area.contains(at) {
            return None;
        }
        let (scene, lod) = (self.scene(graph), self.viewport.lod());
        let at = self.viewport.to_canvas(at);
        let is_at = |uid: Uuid| scene.area(uid).is_some_and(|area| area.contains(at));
        let is_on = |connector: Vec2| {
            let off = (at - connector).abs();
            lod == GraphViewLod::Full && off.cmple(Vec2::splat(CONNECTOR_REACH)).all()
        };
        let in_front = |uid: Uuid| match graph.element(uid)? {
            ElementRef::Node(node) => {
                let blocks = node.kind.blocks().iter().rev();
                let parts = blocks.copied().chain([uid]);
                let port = parts.clone().find_map(|part| {
                    let mut ports = graph.node(part)?.all_ports();
                    let port = ports.find(|port| {
                        let position = scene.port_position(&port.key);
                        position.is_some_and(is_on) && scene.is_port_shown(&port.key)
                    });
                    port.map(|port| port.key.clone())
                });
                let part = || parts.clone().find(|part| is_at(*part));
                port.map(Hit::Port).or_else(|| part().map(Hit::Element))
            }
            ElementRef::ReroutePoint(_) if lod == GraphViewLod::Block => None,
            ElementRef::ReroutePoint(_) => {
                let [arrival, departure] = scene.dots(uid)?;
                if is_on(departure) {
                    Some(Hit::Dot(uid, WireSide::From))
                } else if is_on(arrival) {
                    Some(Hit::Dot(uid, WireSide::To))
                } else {
                    is_at(uid).then_some(Hit::Element(uid))
                }
            }
            ElementRef::Placemat(_) => {
                let title = scene.placemat_title(uid)?;
                title.contains(at).then_some(Hit::Element(uid))
            }
            _ => is_at(uid).then_some(Hit::Element(uid)),
        };
        let stacked = self.stacked(graph);
        let is_mat = |uid: &&Uuid| matches!(graph.element(**uid), Some(ElementRef::Placemat(_)));
        let mats = stacked.iter().take_while(is_mat).count();
        let (mats, others) = stacked.split_at(mats);
        let wire = || {
            let mut wires = graph.wires().filter(|_| lod != GraphViewLod::Block);
            let is_hit = |uid| scene.wire_path(uid).is_some_and(|path| path.is_hit(at));
            wires
                .find(|wire| is_hit(wire.uid))
                .map(|wire| Hit::Element(wire.uid))
        };
        let others = others.iter().rev().find_map(|uid| in_front(*uid));
        others
            .or_else(wire)
            .or_else(|| mats.iter().rev().find_map(|uid| in_front(*uid)))
    }

    /// `isHover` — what the pointer is over. Nothing, in the middle of a gesture.
    pub fn hovered(&self, graph: &GraphModel) -> Option<Hit> {
        match self.gesture {
            Gesture::None => self.hit_test(graph, self.pointer?),
            _ => None,
        }
    }

    /// `getDragRegionSelection` — the box that is being drawn, on the canvas.
    pub fn region(&self) -> Option<Area> {
        match self.gesture {
            Gesture::Region => {
                let to = self.viewport.to_canvas(self.pointer?);
                Area::around([self.pressed?.canvas, to])
            }
            _ => None,
        }
    }

    /// `getSnapGuides`.
    pub fn guides(&self) -> &[SnapGuide] {
        match &self.gesture {
            Gesture::Move { snapped, .. } => &snapped.guides,
            _ => &[],
        }
    }

    /// `isWireDragging` — the wire on the pointer, and where that is on the canvas.
    pub fn wire_drag(&self) -> Option<(&WireDrag, Vec2)> {
        match &self.gesture {
            Gesture::Wire(drag) => Some((drag, self.viewport.to_canvas(self.pointer?))),
            _ => None,
        }
    }
}

/// Selecting.
impl GraphView {
    /// `getSelected`, in the order it was selected.
    pub fn selection(&self) -> &[Uuid] {
        &self.selection
    }

    /// `isSelected`. While a box is drawn, that is also what is in it.
    pub fn is_selected(&self, graph: &GraphModel, uid: Uuid) -> bool {
        let is_in = |region| self.scene(graph).is_selected_by(uid, region);
        self.selection.contains(&uid) || self.region().is_some_and(is_in)
    }

    /// `clearAllSelected` and `addSelected` — selects these and nothing else. What is not in the graph is
    /// left out.
    pub fn select(&mut self, graph: &GraphModel, elements: impl IntoIterator<Item = Uuid>) {
        self.selection.clear();
        for uid in elements {
            if graph.element(uid).is_some() && !self.selection.contains(&uid) {
                self.selection.push(uid);
            }
        }
    }

    /// `selectAllElements` — what a box around everything would.
    pub fn select_all(&mut self, graph: &GraphModel) {
        self.select_region(
            graph,
            Area {
                min: Vec2::NEG_INFINITY,
                max: Vec2::INFINITY,
            },
        );
    }

    /// Selects what is in `region` as well.
    fn select_region(&mut self, graph: &GraphModel, region: Area) {
        let scene = self.scene(graph);
        let blocks = graph.nodes().flat_map(|node| node.kind.blocks()).copied();
        let wires = graph.wires().map(|wire| wire.uid);
        let all = scene.boxes().chain(blocks).chain(wires);
        let inside: Vec<_> = all
            .filter(|uid| scene.is_selected_by(*uid, region))
            .collect();
        let selected = self.selection.iter().copied().chain(inside);
        let selected: Vec<_> = selected.collect();
        self.select(graph, selected);
    }

    /// What of the selection has this capability.
    fn selected_with(&self, graph: &GraphModel, capability: Capabilities) -> Vec<Uuid> {
        let selected = self.selection.iter().copied();
        let can = |uid: &Uuid| graph.capabilities(*uid).has(capability);
        selected.filter(can).collect()
    }
}

/// The pointer.
impl GraphView {
    /// `onGraphViewMouseDown`, `onGraphElementMouseDown`, `onDotMouseDown` and `PortElement.onMouseDown`.
    /// False when it is not on the canvas, or another button is down.
    ///
    /// Left is for what is under it: a connector starts a wire, an element is selected and dragged, and
    /// with nothing there a box is drawn. Right and middle move the canvas, and right selects first.
    pub fn pointer_down(
        &mut self,
        graph: &GraphModel,
        at: Vec2,
        button: i32,
        modifiers: Modifiers,
    ) -> bool {
        self.pointer = Some(at);
        self.forget_what_is_gone(graph);
        if self.pressed.is_some() || !self.viewport.area.contains(at) {
            return false;
        }
        let hit = self.hit_test(graph, at);
        if button == LEFT {
            self.last_pressed = [hit.as_ref().map(Hit::element), self.last_pressed[0]];
        }
        let edge = self.edge_at(graph, at).filter(|_| button == LEFT);
        self.gesture = match (button, hit) {
            (LEFT, _) if edge.is_some() => self.grab_edge(graph, edge),
            (LEFT, Some(Hit::Port(port))) => self.pick_up(graph, LooseEnd::of_port(port)),
            (LEFT, Some(Hit::Dot(point, dot))) => {
                let end = LooseEnd::of_point(graph, point, dot);
                end.map_or(Gesture::None, |end| self.pick_up(graph, end))
            }
            (LEFT, Some(Hit::Element(target))) => self.press(graph, target, modifiers),
            (LEFT, None) => {
                self.selection.clear();
                Gesture::Region
            }
            (RIGHT | MIDDLE, hit) => {
                if let Some(hit) = hit.filter(|_| button == RIGHT) {
                    self.press(graph, hit.element(), modifiers);
                }
                Gesture::Pan
            }
            _ => return false,
        };
        self.pressed = Some(Press {
            button,
            screen: at,
            canvas: self.viewport.to_canvas(at),
        });
        true
    }

    /// `onResizeMouseDown` — takes hold of an edge of a placemat.
    fn grab_edge(&self, graph: &GraphModel, edge: Option<(Uuid, ResizeHandle)>) -> Gesture {
        let area = edge.and_then(|(mat, _)| self.scene(graph).area(mat));
        let Some(((mat, handle), area)) = edge.zip(area) else {
            return Gesture::None;
        };
        let drag = DragResize {
            start: area.min,
            size: area.size(),
            handle,
        };
        Gesture::Resize { mat, drag, area }
    }

    /// `handleMouseDown` of a `WireDragHelper`.
    fn pick_up(&self, graph: &GraphModel, end: LooseEnd) -> Gesture {
        let is_real = graph.port(&end.port).is_some_and(|port| !port.is_missing());
        if self.read_only || !is_real {
            return Gesture::None;
        }
        Gesture::Wire(WireDrag { end, target: None })
    }

    /// Selects an element, and takes hold of all that is selected.
    fn press(&mut self, graph: &GraphModel, target: Uuid, modifiers: Modifiers) -> Gesture {
        if !graph.capabilities(target).has(Capabilities::SELECTABLE) {
            return Gesture::None;
        }
        let was_selected = self.selection.contains(&target);
        if !was_selected {
            if !modifiers.ctrl {
                self.selection.clear();
            }
            self.selection.push(target);
        }
        self.raised.retain(|uid| *uid != target);
        self.raised.push(target);
        // The preview of a drag that the graph would refuse is a lie.
        let elements = if self.read_only {
            Vec::new()
        } else {
            self.selected_movables(graph)
        };
        Gesture::Move {
            target,
            was_selected,
            elements,
            snapped: SnapResult::default(),
        }
    }

    /// What of the selection can be moved, and with a placemat the nodes that are on it.
    fn selected_movables(&self, graph: &GraphModel) -> Vec<Uuid> {
        let mut movables = self.selected_with(graph, Capabilities::MOVABLE);
        for uid in movables.clone() {
            let on_it = graph.contained_nodes(uid, &|node| self.measures.size(node));
            for node in on_it {
                let can_move = graph.capabilities(node).has(Capabilities::MOVABLE);
                if can_move && !movables.contains(&node) {
                    movables.push(node);
                }
            }
        }
        movables
    }

    /// `onDragSourceUpdate`, `onGraphViewDragSourceUpdate` and `handleMouseMove`. It may be anywhere.
    pub fn pointer_move(&mut self, graph: &GraphModel, at: Vec2, modifiers: Modifiers) {
        self.pointer = Some(at);
        self.forget_what_is_gone(graph);
        let Some(press) = self.pressed else {
            return;
        };
        let moved = self.viewport.to_canvas(at) - press.canvas;
        // Its elements are where they were to what follows.
        match std::mem::take(&mut self.gesture) {
            Gesture::Move {
                target,
                was_selected,
                elements,
                ..
            } => {
                let is_click = is_click(press.screen, at);
                let snapped = if is_click {
                    SnapResult::default()
                } else {
                    self.resolve_drag(graph, &elements, moved, modifiers.alt)
                };
                self.gesture = Gesture::Move {
                    target,
                    was_selected,
                    elements,
                    snapped,
                };
            }
            Gesture::Resize { mat, drag, .. } => {
                // One smaller than it can be made stays that until it is pulled.
                let area = if is_click(press.screen, at) {
                    Area::new(drag.start, drag.size)
                } else {
                    self.resized(&drag, moved)
                };
                self.gesture = Gesture::Resize { mat, drag, area };
            }
            Gesture::Wire(drag) => {
                let target = self.wire_target(graph, &drag.end, at);
                self.gesture = Gesture::Wire(WireDrag { target, ..drag });
            }
            Gesture::Pan => {
                if self.viewport.style.allow_pan {
                    self.viewport.set_offset(self.viewport.offset() - moved);
                }
                self.gesture = Gesture::Pan;
            }
            other => self.gesture = other,
        }
    }

    /// `getEndPort` and `getEndReroutePoint`.
    fn wire_target(&self, graph: &GraphModel, end: &LooseEnd, at: Vec2) -> Option<WireTarget> {
        match self.hit_test(graph, at)? {
            Hit::Port(port) => end.fits(graph, &port).then_some(WireTarget::Port(port)),
            Hit::Dot(point, _) => end.to_point(graph, point).map(|_| WireTarget::Point(point)),
            Hit::Element(_) => None,
        }
    }

    /// `resolveDragOffset` — how far to move `elements` when the pointer moved by `moved`. All by the
    /// same, or a tidy row would be drawn to different lines and no longer be one. `is_free` is for the
    /// key that turns snapping off.
    pub fn resolve_drag(
        &self,
        graph: &GraphModel,
        elements: &[Uuid],
        moved: Vec2,
        is_free: bool,
    ) -> SnapResult {
        let unsnapped = SnapResult {
            offset: moved,
            guides: Vec::new(),
        };
        let scene = Scene::new(graph, &self.measures, self.preferences.wire_style);
        let areas = elements.iter().filter_map(|uid| scene.area(*uid));
        let Some(moving) = areas.reduce(Area::union).filter(|_| !is_free) else {
            return unsnapped;
        };
        // A wire has no edge, and a reroute point is so small that it would only jitter.
        let is_target = |uid: &Uuid| !elements.contains(uid) && graph.reroute_point(*uid).is_none();
        let targets = scene.boxes().filter(is_target);
        let targets: Vec<_> = targets.filter_map(|uid| scene.area(uid)).collect();
        let result = snap(moving.moved(moved), &targets, self.snap_settings());
        SnapResult {
            offset: moved + result.offset,
            ..result
        }
    }

    /// `snapSettings`.
    fn snap_settings(&self) -> SnapSettings {
        let scale = self.viewport.scale();
        SnapSettings {
            grid: self.preferences.grid(),
            align: self.preferences.snap_to_elements.then_some(Reach {
                threshold: SNAP_REACH.threshold / scale,
                range: SNAP_REACH.range / scale,
            }),
        }
    }

    /// `snapPosition` — a point on the canvas, put on the grid if there is one.
    pub fn snap_point(&self, at: Vec2) -> Vec2 {
        let grid = self.preferences.grid();
        grid.map_or(at, |size| at.map(|part| round_to(part, size)))
    }

    /// `onDragEnd`, `onGraphViewDragEnd`, `onGraphViewMouseUp` and `handleMouseUp` — what the gesture was
    /// for is done. An error is what the graph has against it.
    pub fn pointer_up(
        &mut self,
        graph: &mut GraphModel,
        at: Vec2,
        button: i32,
        modifiers: Modifiers,
    ) -> Result<(), CommandError> {
        self.pointer_move(graph, at, modifiers);
        let Some(press) = self.pressed.filter(|press| press.button == button) else {
            return Ok(());
        };
        let region = self.region();
        let dropped = self.dragged_block(graph);
        self.pressed = None;
        match std::mem::take(&mut self.gesture) {
            Gesture::Move {
                target,
                was_selected,
                elements,
                snapped,
            } => {
                if is_click(press.screen, at) {
                    self.click(target, was_selected, modifiers);
                    if !modifiers.ctrl {
                        self.press_part(graph, target, at)?;
                    }
                } else if let Some((index, _)) = dropped {
                    let block = target;
                    self.dispatch(graph, Command::MoveBlock { block, index })?;
                } else if !elements.is_empty() {
                    let offset = snapped.offset;
                    self.dispatch(graph, Command::Move { elements, offset })?;
                }
            }
            Gesture::Resize { mat, drag, area } => {
                // A press on the edge alone is no step to undo.
                if area != Area::new(drag.start, drag.size) {
                    let command = Command::Resize {
                        element: mat,
                        position: area.min,
                        size: area.size(),
                    };
                    self.dispatch(graph, command)?;
                }
            }
            Gesture::Region => {
                if let Some(region) = region.filter(|_| !is_click(press.screen, at)) {
                    self.select_region(graph, region);
                }
            }
            Gesture::Pan => {
                if button == RIGHT && is_click(press.screen, at) && !self.read_only {
                    self.requests.push(Request::Menu(at));
                }
            }
            Gesture::Wire(drag) => {
                let pulled = (self.viewport.to_canvas(at) - press.canvas).length();
                if pulled > LEAST_WIRE {
                    self.drop_wire(graph, drag, at)?;
                }
            }
            Gesture::None => {}
        }
        Ok(())
    }

    /// A press that did not become a drag. Only now is it known that the others were not to be moved.
    fn click(&mut self, target: Uuid, was_selected: bool, modifiers: Modifiers) {
        if !modifiers.ctrl {
            self.selection = vec![target];
        } else if was_selected && self.selection.len() > 1 {
            self.selection.retain(|uid| *uid != target);
        }
    }

    fn drop_wire(
        &mut self,
        graph: &mut GraphModel,
        drag: WireDrag,
        at: Vec2,
    ) -> Result<(), CommandError> {
        let command = match &drag.target {
            Some(WireTarget::Port(port)) => Some(drag.end.to_port(port)),
            Some(WireTarget::Point(point)) => drag.end.to_point(graph, *point),
            None => None,
        };
        if let Some(command) = command {
            self.dispatch(graph, command)?;
        } else if self.viewport.area.contains(at) {
            // `dropWiresOutside`.
            self.requests.push(Request::Library {
                position: self.snap_point(self.viewport.to_canvas(at)),
                end: Some(drag.end),
            });
        }
        Ok(())
    }

    /// Whether the pointer has hold of something that can be moved, for the icon it gets.
    pub fn is_moving(&self) -> bool {
        matches!(&self.gesture, Gesture::Move { elements, .. } if !elements.is_empty())
    }

    /// The button that is held down on the canvas.
    pub fn held_button(&self) -> Option<i32> {
        self.pressed.map(|press| press.button)
    }

    /// Lets go of whatever is held, and nothing comes of it.
    pub fn cancel(&mut self) {
        self.gesture = Gesture::None;
        self.pressed = None;
    }

    /// The pointer left the canvas. A gesture goes on without it.
    pub fn pointer_left(&mut self) {
        if self.pressed.is_none() {
            self.pointer = None;
        }
    }

    /// `onDoubleClick` — bends a wire there, or lets the user rename what has its title there, or enters the
    /// graph a node stands for. False when that is nothing, or the first of the two clicks was on something
    /// else: to the UI all of the canvas is one element.
    pub fn double_click(
        &mut self,
        graph: &mut GraphModel,
        at: Vec2,
        button: i32,
    ) -> Result<bool, CommandError> {
        let hit = self.hit_test(graph, at).filter(|_| button == LEFT);
        let target = hit.map(|hit| hit.element());
        let Some(wire) = target.filter(|target| self.last_pressed == [Some(*target); 2]) else {
            return Ok(false);
        };
        if graph.wire(wire).is_none() {
            return Ok(self.open_part(graph, wire, at));
        }
        let command = self.bend(graph, wire, self.viewport.to_canvas(at));
        self.dispatch(graph, command)?;
        Ok(true)
    }

    /// The command that bends a wire at a place on the canvas, at whichever of its pieces is nearest.
    pub(super) fn bend(&self, graph: &GraphModel, wire: Uuid, at: Vec2) -> Command {
        let way = self.scene(graph).wire_way(wire);
        Command::InsertReroutePoint {
            wire,
            index: insert_index(at, &way.unwrap_or_default()),
            position: self.snap_point(WireReroutePointModel::center_to_position(at)),
        }
    }

    /// `onMouseWheel`. False when nothing changed.
    pub fn wheel(&mut self, at: Vec2, steps: f32) -> bool {
        self.viewport.area.contains(at) && self.viewport.zoom(at, steps)
    }
}

/// Whether a press at `from` that was let go at `to` was no drag: less than a pixel.
fn is_click(from: Vec2, to: Vec2) -> bool {
    from.distance_squared(to) < 1.0
}

/// The keyboard, and what it and the menu do.
impl GraphView {
    /// `onKeyDown`. False for a key that means nothing here.
    pub fn key_down(&mut self, graph: &mut GraphModel, key: i32) -> Result<bool, CommandError> {
        if key != KEY_DELETE || self.read_only {
            return Ok(false);
        }
        self.delete_selection(graph)?;
        Ok(true)
    }

    /// `claimsCommand` — whether [`execute`](Self::execute) does this one. All but copying and selecting
    /// change the graph.
    pub fn claims(&self, command: &str) -> bool {
        match command {
            "copy" | "select-all" => true,
            "undo" | "redo" | "cut" | "duplicate" | "paste" => !self.read_only,
            _ => false,
        }
    }

    /// `onExecuteCommand` — one of the `CommandEvents`. False for one that is not claimed.
    pub fn execute(
        &mut self,
        graph: &mut GraphModel,
        command: &str,
        game: &dyn Game,
    ) -> Result<bool, CommandError> {
        if !self.claims(command) {
            return Ok(false);
        }
        match command {
            "select-all" => self.select_all(graph),
            "undo" => {
                self.undo(graph);
            }
            "redo" => {
                self.redo(graph);
            }
            "copy" => {
                self.copy_to(graph, game);
            }
            "cut" => {
                // Only what was copied goes.
                let mut elements = self.copyable(graph);
                elements.retain(|uid| graph.capabilities(*uid).has(Capabilities::DELETABLE));
                if self.copy_to(graph, game) {
                    self.dispatch(graph, Command::Delete(elements))?;
                }
            }
            "duplicate" => self.duplicate(graph)?,
            _ => {
                let copied = serde_json::from_str::<CopiedElements>(&game.clipboard());
                if let Ok(copied) = copied {
                    let at = self.pointer.map(|at| self.viewport.to_canvas(at));
                    self.paste(graph, copied, at)?;
                }
            }
        }
        Ok(true)
    }

    /// `deleteSelectedElements`.
    pub fn delete_selection(&mut self, graph: &mut GraphModel) -> Result<(), CommandError> {
        let elements = self.selected_with(graph, Capabilities::DELETABLE);
        self.dispatch(graph, Command::Delete(elements)).map(drop)
    }

    /// What of the selection can be copied by itself. A wire is copied with the nodes at its ends, and a
    /// block with its context.
    pub(super) fn copyable(&self, graph: &GraphModel) -> Vec<Uuid> {
        let mut elements = self.selected_with(graph, Capabilities::COPIABLE);
        elements.retain(|uid| match graph.element(*uid) {
            Some(ElementRef::Node(node)) => node.kind.context().is_none(),
            Some(ElementRef::Placemat(_) | ElementRef::StickyNote(_)) => true,
            _ => false,
        });
        elements
    }

    /// `copySelectedElements`. `None` when nothing of the selection can be copied.
    pub fn copy(&self, graph: &GraphModel) -> Option<CopiedElements> {
        let elements = self.copyable(graph);
        let corners = elements.iter().filter_map(|uid| graph.position(*uid));
        Some(CopiedElements {
            anchor: Some(corners.reduce(Vec2::min)?),
            elements: graph.copy_elements(&elements),
        })
    }

    pub(super) fn copy_to(&self, graph: &GraphModel, game: &dyn Game) -> bool {
        let text = self
            .copy(graph)
            .and_then(|copied| serde_json::to_string(&copied).ok());
        if let Some(text) = &text {
            game.set_clipboard(text);
        }
        text.is_some()
    }

    /// `pasteElementsAt` — with its corner `at` that place on the canvas, or next to what was copied.
    /// Refused when there is nothing in it for this graph.
    pub fn paste(
        &mut self,
        graph: &mut GraphModel,
        copied: CopiedElements,
        at: Option<Vec2>,
    ) -> Result<(), CommandError> {
        if !graph.can_paste(&copied.elements) {
            return Err(CommandError::Refused);
        }
        let offset = at.zip(copied.anchor);
        let offset = offset.map_or(PASTE_OFFSET, |(at, anchor)| self.snap_point(at) - anchor);
        let command = Command::Paste {
            copied: copied.elements,
            offset,
            own_path: self.own_path.clone(),
        };
        self.dispatch(graph, command).map(drop)
    }

    /// `duplicateSelectedElements`.
    pub fn duplicate(&mut self, graph: &mut GraphModel) -> Result<(), CommandError> {
        let Some(copied) = self.copy(graph) else {
            return Ok(());
        };
        let command = Command::Paste {
            copied: copied.elements,
            offset: PASTE_OFFSET,
            own_path: None,
        };
        self.dispatch(graph, command).map(drop)
    }

    /// `createPlacematFromSelection` — the command that puts one around what is selected, or a small one
    /// `at` that place.
    pub(super) fn placemat_command(&self, graph: &GraphModel, at: Vec2) -> Command {
        const PADDING: f32 = 20.0;
        let scene = self.scene(graph);
        let boxes = self.selection.iter().filter_map(|uid| scene.area(*uid));
        let area = match boxes.reduce(Area::union) {
            Some(around) => {
                let area = around.grown(PADDING);
                let title = Vec2::new(0.0, PLACEMAT_TITLE_HEIGHT);
                Area {
                    min: area.min - title,
                    ..area
                }
            }
            None => Area::new(at, Vec2::new(200.0, 150.0)),
        };
        Command::CreatePlacemat {
            name: "Placemat".into(),
            position: area.min,
            size: area.size(),
        }
    }

    /// `getPortalsWireData` — where to cut these wires. One that ends at a missing port, or at a node
    /// that has not been laid out, is left out.
    pub(super) fn portal_cuts(&self, graph: &GraphModel, wires: &[Uuid]) -> Vec<PortalCut> {
        let scene = self.scene(graph);
        let is_real = |key| graph.port(key).is_some_and(|port| !port.is_missing());
        let cut = |uid: &Uuid| {
            let wire = graph.wire(*uid)?;
            let is_whole = is_real(&wire.from) && is_real(&wire.to);
            Some(PortalCut {
                wire: *uid,
                start: scene.port_position(&wire.from).filter(|_| is_whole)?,
                end: scene.port_position(&wire.to)?,
            })
        };
        wires.iter().filter_map(cut).collect()
    }

    /// `onGraphViewDragPerform` — the graph in the file at `path` was dropped `at` that place on screen,
    /// and gets a node. Refused for the graph itself, and for one of a kind that this does not take.
    pub fn drop_graph(
        &mut self,
        graph: &mut GraphModel,
        path: &str,
        at: Vec2,
    ) -> Result<(), CommandError> {
        let target = SubgraphTarget::External(path.into());
        let kind = graph.with_subgraph(&target, |inner| inner.graph().name().to_owned());
        let host = graph.graph();
        let takes = |kind: String| {
            let mut others = host.subgraph_types().into_iter();
            kind == host.name() || others.any(|other| other.name() == kind)
        };
        let is_own = self.own_path.as_deref() == Some(path);
        if is_own || !self.viewport.area.contains(at) || !kind.is_none_or(takes) {
            return Err(CommandError::Refused);
        }
        // The path of a resource is in parentheses.
        let inside = path.strip_suffix(')').unwrap_or(path);
        let file = inside.rsplit(['/', '\\', ':']).next().unwrap_or(inside);
        let name = file.split('.').next().unwrap_or(file);
        let node = NewNode {
            source: NodeSource::ImportedSubgraph(path.into(), name.into()),
            position: self.snap_point(self.viewport.to_canvas(at)),
            connection: Connection::None,
        };
        self.dispatch(graph, Command::CreateNodes(vec![node]))
            .map(drop)
    }
}
