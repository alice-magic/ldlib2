//! `gui/command/` — everything the canvas does to a graph, by name. What takes it back is
//! [`history`](super::history).
//!
//! # The commands
//!
//! They are an enum. Java's are 26 classes, each a constructor, a name and one call to the model, which
//! has the work in it. A command only has to be looked at to be refused, by a graph that does not allow
//! some, and `match` is how. The open side is [`GraphView::edit`](super::canvas::GraphView::edit): any
//! closure, with a name for the undo menu.
//!
//! | Java | Here |
//! |---|---|
//! | `DeleteElements`, `RemoveBlock` | [`Command::Delete`]. A block is an element |
//! | `MoveElements`, `ResizeElement` | [`Command::Move`], [`Command::Resize`] |
//! | `PasteElements`, `CreatePlacemat`, `CreateStickyNote` | the same |
//! | `CreateWire`, `InsertReroutePoint`, `ReSourceReroutePoint`, `ConvertWiresToPortals` | the same |
//! | `CreateNode`, `ImportExternalSubgraph`, `CreateLocalSubgraph`, `CreateForeignLocalSubgraph` | [`Command::CreateNodes`]. They differ in the [`NodeSource`] |
//! | `CreateSubgraphFromSelection` | [`Command::ExtractSubgraph`] |
//! | `InsertBlock`, `MoveBlock` | the same |
//! | `RenameElement`, `SetElementColor`, `ResetElementColor` | [`Command::Rename`], and [`Command::SetColor`] with a colour or none |
//! | the four of `VariableDeclarationCommands` | the same |
//! | `AutoLayout` | the same, in `arrange` |
//!
//! # What was dropped
//!
//! - `getSource`, which merges steps from one source. No command has one.
//! - The half of `getDropWireModelsToDelete` that is about moving wires, and `CreateNode` on existing
//!   wires that are no ghosts. The method that would, `moveWires`, is empty.
//! - `updateSubGraphs` after a variable changed. The nodes of the graph around follow by themselves, see
//!   [`edit_local_subgraph`](GraphModel::edit_local_subgraph).
//!
//! # Deviations
//!
//! - Collapsing from the menu is a command. In Java it goes around them, so it cannot be undone and works
//!   on a graph that is read only.
//! - Two ports that are connected are not connected again. Java adds a second wire between the same two,
//!   where the ports take any number.
//! - A wire is only drawn through a reroute point whose wires come from the same output.
//! - A node dropped on a wire takes its place only when it fits both ends. Java cuts the wire anyway.
//! - If one of several wires cannot become portals, none does.
//! - What a command made is selected, nodes too, where Java has an empty `if` for it.

use std::collections::{HashMap, HashSet};
use std::fmt;

use glam::Vec2;
use serde_json::Value;
use uuid::Uuid;

use super::layout::GraphLayoutAlgorithm;
use super::scene::Measures;
use crate::nodegraph::graph::{ElementRef, GraphError, GraphModel};
use crate::nodegraph::node::{NodeKind, NodeModel, SubgraphTarget};
use crate::nodegraph::port::{PortCapacity, PortDirection, PortKey};
use crate::nodegraph::types::TypeHandle;
use crate::nodegraph::variable::{ModifierFlags, VariableCreationInfos, VariableScope};
use crate::nodegraph::wire::WireSide;

/// How far from the ports of a cut wire its two portals are, and how high a port is.
const ENTRY_DISTANCE: f32 = 120.0;
const EXIT_DISTANCE: f32 = 100.0;
const PORT_HEIGHT: f32 = 12.0;

/// Why a command was not done. The graph is as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandError {
    /// `readOnly` — the view only shows the graph.
    ReadOnly,
    /// `commandInterceptor` said no.
    Vetoed,
    /// The graph did not take it, or not all of it: something it is about is gone, or not allowed there.
    Refused,
    /// The same, and the graph says why.
    Graph(GraphError),
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReadOnly => f.write_str("the graph is read only"),
            Self::Vetoed => f.write_str("the command is not allowed here"),
            Self::Refused => f.write_str("the graph does not take that"),
            Self::Graph(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for CommandError {}

impl From<GraphError> for CommandError {
    fn from(error: GraphError) -> Self {
        Self::Graph(error)
    }
}

/// What came of a command.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// The elements it made.
    pub created: Vec<Uuid>,
    /// `notifyPasteSkipped` — the titles of what a paste left out.
    pub skipped: Vec<String>,
}

impl Outcome {
    fn created(uid: Uuid) -> Self {
        Self {
            created: vec![uid],
            ..Self::default()
        }
    }
}

/// The end of a wire that is held by the pointer, by what it hangs from.
///
/// A reroute point stands for the ports on both sides of it. Taken by the dot that wires leave from, it
/// is the output they come from, and a new wire is another branch. Taken by the one they arrive at, it is
/// what they lead to, and another output for one is another for all.
#[derive(Clone, Debug, PartialEq)]
pub struct LooseEnd {
    /// `draggedPort`.
    pub port: PortKey,
    /// The point it was taken from, and which of its dots: [`WireSide::From`] is the one wires leave.
    pub point: Option<(Uuid, WireSide)>,
}

impl LooseEnd {
    /// From a port itself.
    pub fn of_port(port: PortKey) -> Self {
        Self { port, point: None }
    }

    /// `onDotMouseDown` — from a dot of a reroute point. `None` when no wire goes through it.
    pub fn of_point(graph: &GraphModel, point: Uuid, dot: WireSide) -> Option<Self> {
        let port = match dot {
            WireSide::From => graph.reroute_source(point)?.clone(),
            // Any of them will do: they all take what the source has.
            WireSide::To => {
                let wire = *graph.wires_through(point).first()?;
                graph.wire(wire)?.to.clone()
            }
        };
        Some(Self {
            port,
            point: Some((point, dot)),
        })
    }

    /// Whether it may be connected to `port`. One that stands for all that a point leads to has to fit
    /// all of it: Java looks at one, and says that they agree.
    pub fn fits(&self, graph: &GraphModel, port: &PortKey) -> bool {
        match self.point {
            Some((point, WireSide::To)) => fits_all(graph, point, port),
            _ => graph.is_compatible_port(&self.port, port),
        }
    }

    /// `createNewWire` — what it means to drop it on a port.
    pub fn to_port(&self, port: &PortKey) -> Command {
        let (from, to) = match self.port.direction {
            PortDirection::Output => (&self.port, port),
            PortDirection::Input => (port, &self.port),
        };
        match self.point {
            Some((point, WireSide::To)) => Command::SetRerouteSource {
                point,
                source: port.clone(),
            },
            point => Command::CreateWire {
                from: from.clone(),
                to: to.clone(),
                via: point.map(|(point, _)| point),
            },
        }
    }

    /// `canDropOnReroutePoint` and `dropOnReroutePoint` — what it means to drop it on another point: an
    /// input becomes a branch of it, and an output the source of all its wires. `None` when that would
    /// connect what does not fit, or change nothing.
    pub fn to_point(&self, graph: &GraphModel, point: Uuid) -> Option<Command> {
        let source = graph.reroute_source(point)?;
        if self.port.direction == PortDirection::Input {
            let fits = graph.is_compatible_port(&self.port, source);
            return fits.then(|| Command::CreateWire {
                from: source.clone(),
                to: self.port.clone(),
                via: Some(point),
            });
        }
        let is_new = self.port != *source && fits_all(graph, point, &self.port);
        is_new.then(|| Command::SetRerouteSource {
            point,
            source: self.port.clone(),
        })
    }
}

/// Whether `source` may be where all wires through a point come from.
fn fits_all(graph: &GraphModel, point: Uuid, source: &PortKey) -> bool {
    graph.wires_through(point).into_iter().all(|wire| {
        let wire = graph.wire(wire);
        wire.is_some_and(|wire| graph.is_compatible_port(source, &wire.to))
    })
}

/// `CreateNodeCommand.NodeData` — a node to make.
#[derive(Clone, Debug)]
pub struct NewNode {
    /// What node.
    pub source: NodeSource,
    /// `position`.
    pub position: Vec2,
    /// `ConnectionsToMake` — what to connect it to.
    pub connection: Connection,
}

/// What a [`NewNode`] is made from. In Java that is a `NodeModelLibraryItem`, or one of four fields.
#[derive(Clone, Debug)]
pub enum NodeSource {
    /// A user's node, by its class.
    Class(String),
    /// A constant of this type and value.
    Constant(TypeHandle, Value),
    /// `variableDeclaration` — a node for a variable.
    Variable(Uuid),
    /// `variableCreationInfos` — a new variable, and a node for it.
    NewVariable(VariableCreationInfos),
    /// `CreateLocalSubgraphCommand` and its foreign twin — an empty graph of this class, or of the
    /// graph's own, and a node of this name for it.
    NewSubgraph(Option<String>, String),
    /// `ImportExternalSubgraphCommand` — the graph at this path, and a node of this name for it.
    ImportedSubgraph(String, String),
}

/// `CreateNodeCommand.ConnectionsToMake`.
#[derive(Clone, Debug, Default)]
pub enum Connection {
    /// `NONE`.
    #[default]
    None,
    /// `EXISTING_PORT`, and `EXISTING_WIRES` for the wire that was dropped where there was nothing.
    To {
        /// What to connect it to.
        end: LooseEnd,
        /// `portToConnect` — the name of the new node's port. The first that fits, without one.
        port: Option<String>,
    },
    /// `INSERT_ON_WIRE` — between the two ends of this wire.
    OnWire(Uuid),
}

/// `ConvertWiresToPortalsCommand.PortalData` — a wire to cut, and where its two ports are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortalCut {
    /// `wire`.
    pub wire: Uuid,
    /// `start`.
    pub start: Vec2,
    /// `end`.
    pub end: Vec2,
}

/// `IGraphCommand`, see [the module](self).
#[derive(Clone, Debug)]
pub enum Command {
    /// `DeleteElementsCommand`.
    Delete(Vec<Uuid>),
    /// `MoveElementsCommand` — all by the same, so that a tidy row stays one.
    Move {
        /// `movables`.
        elements: Vec<Uuid>,
        /// `localOffset`. Snapping it is up to whoever asks.
        offset: Vec2,
    },
    /// `ResizeElementCommand`, for a placemat, and for a note.
    Resize {
        /// `model`.
        element: Uuid,
        /// `position` — both, for it may be dragged by its upper left.
        position: Vec2,
        /// `size`.
        size: Vec2,
    },
    /// `PasteElementsCommand`.
    Paste {
        /// `data` — what [`GraphModel::copy_elements`] returned.
        copied: Value,
        /// `positionOffset`.
        offset: Vec2,
        /// The file this graph is, which it cannot have in itself. That is `acceptsExternalPath`.
        own_path: Option<String>,
    },
    /// `CreatePlacematCommand`.
    CreatePlacemat {
        /// `name`.
        name: String,
        /// `position`.
        position: Vec2,
        /// `size`.
        size: Vec2,
    },
    /// `CreateStickyNoteCommand`, at this place.
    CreateStickyNote(Vec2),
    /// `CreateWireCommand`. Wires that have to give way do.
    CreateWire {
        /// `fromPortModel`, an output.
        from: PortKey,
        /// `toPortModel`, an input.
        to: PortKey,
        /// `routeVia` — the reroute point to draw it through.
        via: Option<Uuid>,
    },
    /// `InsertReroutePointCommand` — bend a wire. It stays connected to what it was.
    InsertReroutePoint {
        /// `wireModel`.
        wire: Uuid,
        /// `index` — which piece to bend, see [`insert_index`](super::wire::insert_index).
        index: usize,
        /// The corner of the point.
        position: Vec2,
    },
    /// `ReSourceReroutePointCommand` — another output for all wires through a point.
    SetRerouteSource {
        /// `reroutePoint`.
        point: Uuid,
        /// `sourcePort`.
        source: PortKey,
    },
    /// `ConvertWiresToPortalsCommand`.
    WiresToPortals(Vec<PortalCut>),
    /// `CreateNodeCommand`.
    CreateNodes(Vec<NewNode>),
    /// `CreateSubgraphFromSelectionCommand`.
    ExtractSubgraph(Vec<Uuid>),
    /// `InsertBlockCommand`.
    InsertBlock {
        /// `contextNodeModel`.
        context: Uuid,
        /// `blockType`.
        class: String,
        /// `index`, or `None` for the end.
        index: Option<usize>,
    },
    /// `MoveBlockCommand` — to another place in its context.
    MoveBlock {
        /// The block.
        block: Uuid,
        /// `to`.
        index: usize,
    },
    /// `RenameElementCommand`.
    Rename {
        /// `targetUid`.
        element: Uuid,
        /// `newName`.
        name: String,
    },
    /// `SetElementColorCommand`, and `ResetElementColorCommand` without a colour.
    SetColor {
        /// `targetUid`.
        element: Uuid,
        /// `newColor`.
        color: Option<i32>,
    },
    /// `setCollapsed`, from the menu.
    SetCollapsed {
        /// Which nodes.
        nodes: Vec<Uuid>,
        /// Whether to collapse them, or to open them.
        collapsed: bool,
    },
    /// `CreateGraphVariableDeclarationCommand`.
    CreateVariable(VariableCreationInfos),
    /// `ChangeVariableModifiersCommand`. The scope follows: what is an input or an output is exposed.
    SetVariableModifiers {
        /// `variableDeclarationModels`.
        variables: Vec<Uuid>,
        /// `modifierFlags`.
        modifiers: ModifierFlags,
    },
    /// `CreateGroupCommand`.
    CreateGroup {
        /// `groupName`.
        name: String,
        /// `parentGroup`, or `None` for the section the graph starts with.
        parent: Option<Uuid>,
        /// `indexInGroup`, or `None` for the end.
        index: Option<usize>,
    },
    /// `MoveGroupItemCommand` — a variable or a group, into a group or within it.
    MoveGroupItem {
        /// `item`.
        item: Uuid,
        /// `targetGroup`.
        group: Uuid,
        /// `index`, or `None` for the end.
        index: Option<usize>,
    },
    /// `AutoLayoutCommand`, see `arrange`.
    AutoLayout {
        /// `selection`. Empty for all there is.
        selection: Vec<Uuid>,
        /// `algorithm`.
        algorithm: GraphLayoutAlgorithm,
        /// The grid to put everything on.
        grid: Option<f32>,
    },
}

impl Command {
    /// `getCommandName` — a translation key.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Delete(_) => "graph.commands.delete",
            Self::Move { .. } => "graph.commands.move",
            Self::Resize { .. } => "graph.commands.resize",
            Self::Paste { .. } => "ldlib.gui.editor.menu.paste",
            Self::CreatePlacemat { .. } => "graph.commands.create_placemat",
            Self::CreateStickyNote(_) => "graph.commands.create_sticky_note",
            Self::CreateWire { .. } => "graph.commands.create_wire",
            Self::InsertReroutePoint { .. } => "graph.commands.insert_reroute_point",
            Self::SetRerouteSource { .. } => "graph.commands.resource_reroute_point",
            Self::WiresToPortals(_) => "graph.commands.covert_wires_to_portals",
            Self::CreateNodes(nodes) => match nodes.first().map(|node| &node.source) {
                Some(NodeSource::NewSubgraph(None, _)) => "graph.commands.create_local_subgraph",
                Some(NodeSource::NewSubgraph(..)) => "graph.commands.create_foreign_local_subgraph",
                Some(NodeSource::ImportedSubgraph(..)) => "graph.commands.import_external_subgraph",
                _ => "graph.commands.create_node",
            },
            Self::ExtractSubgraph(_) => "graph.commands.create_subgraph_from_selection",
            Self::InsertBlock { .. } => "graph.commands.insert_block",
            Self::MoveBlock { .. } => "graph.commands.move_block",
            Self::Rename { .. } => "graph.commands.rename",
            Self::SetColor { color: Some(_), .. } => "graph.commands.color",
            Self::SetColor { color: None, .. } => "graph.commands.color_reset",
            Self::SetCollapsed { .. } => "graph.toggle_collapse",
            Self::CreateVariable(_) => "graph.commands.create_variable",
            Self::SetVariableModifiers { .. } => "graph.commands.change_variable_modifiers",
            Self::CreateGroup { .. } => "graph.commands.create_group",
            Self::MoveGroupItem { .. } => "graph.commands.move_group_item",
            Self::AutoLayout { .. } => "graph.commands.auto_layout",
        }
    }

    /// `execute` — does it, and leaves the graph half changed if that fails.
    /// [`History::run`](super::history::History::run) is what makes it whole.
    pub fn execute(
        &self,
        graph: &mut GraphModel,
        measures: &Measures,
    ) -> Result<Outcome, CommandError> {
        match self {
            Self::Delete(elements) => graph.delete_elements(elements),
            Self::Move { elements, offset } => {
                done(offset.is_finite())?;
                for element in elements {
                    graph.move_by(*element, *offset);
                }
            }
            Self::Resize {
                element,
                position,
                size,
            } => resize(graph, *element, *position, *size)?,
            Self::Paste {
                copied,
                offset,
                own_path,
            } => {
                done(offset.is_finite())?;
                let is_other = |path: &str| own_path.as_deref() != Some(path);
                let points = graph.reroute_points().map(|point| point.uid);
                let before: HashSet<_> = points.collect();
                let pasted = graph.paste_elements(copied, *offset, &is_other);
                let points = graph.reroute_points().map(|point| point.uid);
                let points = points.filter(|point| !before.contains(point));
                let mut new = pasted.elements.iter().copied().chain(points);
                done(new.all(|uid| can_be_saved(graph, uid)))?;
                return Ok(Outcome {
                    created: pasted.elements,
                    skipped: pasted.skipped,
                });
            }
            Self::CreatePlacemat {
                name,
                position,
                size,
            } => {
                done(position.is_finite() && size.is_finite())?;
                let mat = graph.create_placemat(name, *position, *size);
                return Ok(Outcome::created(mat));
            }
            Self::CreateStickyNote(position) => {
                done(position.is_finite())?;
                return Ok(Outcome::created(graph.create_sticky_note(*position)));
            }
            Self::CreateWire { from, to, via } => create_wire(graph, from, to, *via)?,
            Self::InsertReroutePoint {
                wire,
                index,
                position,
            } => {
                done(position.is_finite())?;
                let point = graph.insert_reroute_point(*wire, *index, *position);
                return Ok(Outcome::created(made(point)?));
            }
            Self::SetRerouteSource { point, source } => {
                done(graph.set_reroute_source(*point, source))?;
            }
            Self::WiresToPortals(cuts) => {
                let mut entries = HashMap::new();
                for cut in cuts {
                    let start = cut.start + Vec2::X * ENTRY_DISTANCE;
                    let end = cut.end - Vec2::X * EXIT_DISTANCE;
                    made(graph.create_portals_from_wire(
                        cut.wire,
                        start,
                        end,
                        PORT_HEIGHT,
                        &mut entries,
                    ))?;
                }
            }
            Self::CreateNodes(nodes) => {
                let nodes = nodes.iter().map(|node| create_node(graph, node));
                let created = nodes.collect::<Result<_, _>>()?;
                return Ok(Outcome {
                    created,
                    ..Outcome::default()
                });
            }
            Self::ExtractSubgraph(selection) => {
                let node = graph.extract_to_local_subgraph(selection);
                return Ok(Outcome::created(made(node)?));
            }
            Self::InsertBlock {
                context,
                class,
                index,
            } => {
                let block = graph.insert_block(*context, class, *index)?;
                return Ok(Outcome::created(block));
            }
            Self::MoveBlock { block, index } => done(graph.move_block(*block, *index))?,
            Self::Rename { element, name } => {
                made(graph.element(*element))?;
                graph.rename(*element, name);
            }
            Self::SetColor { element, color } => {
                made(graph.element(*element))?;
                graph.set_color(*element, *color);
            }
            Self::SetCollapsed { nodes, collapsed } => {
                for node in nodes {
                    graph.edit_node(*node, |node| node.collapsed = *collapsed);
                }
            }
            Self::CreateVariable(infos) => {
                let variable = graph.create_variable(infos.clone());
                return Ok(Outcome::created(made(variable)?));
            }
            Self::SetVariableModifiers {
                variables,
                modifiers,
            } => {
                for variable in variables {
                    graph.edit_variable(*variable, |variable| {
                        variable.modifiers = *modifiers;
                        variable.scope = match modifiers {
                            ModifierFlags::None => VariableScope::Local,
                            _ => VariableScope::Exposed,
                        };
                    });
                }
            }
            Self::CreateGroup {
                name,
                parent,
                index,
            } => {
                let group = graph.create_group(name, &[]);
                let parent = parent.or_else(|| graph.parent_group(group));
                done(graph.insert_item(made(parent)?, group, *index))?;
                return Ok(Outcome::created(group));
            }
            Self::MoveGroupItem { item, group, index } => {
                done(graph.insert_item(*group, *item, *index))?;
            }
            Self::AutoLayout {
                selection,
                algorithm,
                grid,
            } => super::arrange::auto_layout(graph, measures, selection, *algorithm, *grid),
        }
        Ok(Outcome::default())
    }
}

/// The model says no with a `false`,
fn done(is_done: bool) -> Result<(), CommandError> {
    is_done.then_some(()).ok_or(CommandError::Refused)
}

/// or with a `None`.
fn made<T>(made: Option<T>) -> Result<T, CommandError> {
    made.ok_or(CommandError::Refused)
}

/// Whether an element is somewhere, and of some size. What is copied can have more digits than an `f32`
/// has room for. That is infinite then, which is saved as nothing, and the next undo would not find it.
fn can_be_saved(graph: &GraphModel, uid: Uuid) -> bool {
    let size = match graph.element(uid) {
        Some(ElementRef::Node(node)) => Vec2::splat(node.settings.min_width),
        Some(ElementRef::Placemat(mat)) => mat.size,
        Some(ElementRef::StickyNote(note)) => note.size,
        _ => Vec2::ZERO,
    };
    size.is_finite() && graph.position(uid).is_some_and(Vec2::is_finite)
}

fn resize(
    graph: &mut GraphModel,
    element: Uuid,
    position: Vec2,
    size: Vec2,
) -> Result<(), CommandError> {
    done(position.is_finite() && size.is_finite())?;
    let size = size.max(Vec2::ZERO);
    match graph.element(element) {
        Some(ElementRef::Placemat(_)) => {
            graph.edit_placemat(element, |mat| (mat.position, mat.size) = (position, size));
        }
        Some(ElementRef::StickyNote(_)) => {
            graph.edit_sticky_note(element, |note| {
                (note.position, note.size) = (position, size)
            });
        }
        _ => return Err(CommandError::Refused),
    }
    Ok(())
}

fn create_wire(
    graph: &mut GraphModel,
    from: &PortKey,
    to: &PortKey,
    via: Option<Uuid>,
) -> Result<(), CommandError> {
    done(via.is_none_or(|point| graph.reroute_source(point) == Some(from)))?;
    let wire = match graph.wire_between(from, to) {
        Some(wire) => wire,
        None => {
            let in_the_way = [from, to].map(|port| displaced_wires(graph, port));
            graph.delete_wires(&in_the_way.concat());
            made(graph.create_wire(from, to))?
        }
    };
    if via.is_some() {
        // It may have gone with the last wire through it.
        done(graph.set_route(wire, via))?;
        // That takes away the points that no wire goes through any more, also when no wire goes.
        graph.delete_wires(&[]);
    }
    Ok(())
}

/// `getDropWireModelsToDelete` — the wires that have to go for one more at `port`.
///
/// None, where any number may be. Where there is room for one, that is the one, and also those at the
/// parts of the port, or at the port it is a part of: they bring the same value.
fn displaced_wires(graph: &GraphModel, port: &PortKey) -> Vec<Uuid> {
    let (Some(node), Some(model)) = (graph.node(port.node), graph.port(port)) else {
        return Vec::new();
    };
    if model.capacity() == PortCapacity::Multiple {
        return Vec::new();
    }
    let ports = node.ports(port.direction);
    let is_part_of = |part: &str, whole: &str| {
        let parent = |name: &&str| ports.get(name).and_then(|port| port.parent.as_deref());
        std::iter::successors(Some(part), parent).any(|name| name == whole)
    };
    let related = ports.iter().filter(|other| {
        let other = &other.key.name;
        is_part_of(other, &port.name) || is_part_of(&port.name, other)
    });
    let wires = related.flat_map(|other| graph.wires_for_port(&other.key));
    wires.copied().collect()
}

fn create_node(graph: &mut GraphModel, new: &NewNode) -> Result<Uuid, CommandError> {
    done(new.position.is_finite())?;
    let at = new.position;
    let node = match &new.source {
        NodeSource::Class(class) => made(graph.create_node(class, at))?,
        NodeSource::Constant(data_type, value) => {
            made(graph.create_constant_node(data_type.clone(), value.clone(), at))?
        }
        NodeSource::Variable(variable) => create_variable_node(graph, *variable, at)?,
        NodeSource::NewVariable(infos) => {
            let variable = made(graph.create_variable(infos.clone()))?;
            create_variable_node(graph, variable, at)?
        }
        NodeSource::NewSubgraph(class, name) => {
            let subgraph = made(graph.create_local_subgraph(class.as_deref()))?;
            let target = SubgraphTarget::Local(graph.add_local_subgraph(subgraph));
            create_subgraph_node(graph, target, name, at)?
        }
        NodeSource::ImportedSubgraph(path, name) => {
            let target = SubgraphTarget::External(path.clone());
            create_subgraph_node(graph, target, name, at)?
        }
    };
    connect(graph, node, &new.connection)?;
    Ok(node)
}

fn create_variable_node(
    graph: &mut GraphModel,
    variable: Uuid,
    position: Vec2,
) -> Result<Uuid, CommandError> {
    done(graph.can_create_variable_node(variable))?;
    made(graph.create_variable_node(variable, position))
}

fn create_subgraph_node(
    graph: &mut GraphModel,
    target: SubgraphTarget,
    name: &str,
    position: Vec2,
) -> Result<Uuid, CommandError> {
    let ports = Vec::new();
    let node = NodeModel::new(NodeKind::Subgraph { target, ports });
    Ok(graph.add_node(node.named(name).at(position))?)
}

/// Connects a new node. One without a port that fits stays as it is.
fn connect(
    graph: &mut GraphModel,
    node: Uuid,
    connection: &Connection,
) -> Result<(), CommandError> {
    let fitting = |graph: &GraphModel, port: &PortKey| {
        let ports = graph.compatible_ports(node, port);
        let keys = ports.into_iter().map(|port| port.key.clone());
        keys.collect::<Vec<_>>()
    };
    match connection {
        Connection::None => Ok(()),
        Connection::To { end, port } => {
            let mut ports = fitting(graph, &end.port).into_iter();
            let is_wanted = |own: &PortKey| port.as_ref().is_none_or(|name| own.name == *name);
            let own = ports.find(|own| is_wanted(own) && end.fits(graph, own));
            let Some(own) = own else {
                return Ok(());
            };
            match end.to_port(&own) {
                Command::CreateWire { from, to, via } => create_wire(graph, &from, &to, via),
                Command::SetRerouteSource { point, source } => {
                    done(graph.set_reroute_source(point, &source))
                }
                _ => Ok(()),
            }
        }
        Connection::OnWire(wire) => {
            let model = made(graph.wire(*wire))?.clone();
            let into = fitting(graph, &model.from).into_iter().next();
            let out_of = fitting(graph, &model.to).into_iter().next();
            let (Some(into), Some(out_of)) = (into, out_of) else {
                return Ok(());
            };
            graph.delete_wires(&[*wire]);
            create_wire(graph, &model.from, &into, None)?;
            create_wire(graph, &out_of, &model.to, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::fixture::{TestGraph, graph, input, node, output, pair};
    use super::super::history::{History, run};
    use super::*;
    use crate::nodegraph::variable::VariableKind;
    use crate::syncdata::PersistedSerializable;

    /// Does it, takes it back, does it again, and takes it back.
    #[track_caller]
    fn there_and_back(graph: &mut GraphModel, command: &Command) -> Outcome {
        let before = graph.to_value();
        let mut history = History::new(graph);
        let outcome = run(&mut history, graph, command).unwrap();
        let after = graph.to_value();
        assert_ne!(after, before, "{command:?} did nothing");
        assert_eq!(history.undo_name(), Some(command.name()));
        for _ in 0..2 {
            assert!(history.undo(graph) && !history.undo(graph));
            assert_eq!(graph.to_value(), before, "{command:?}");
            assert!(history.redo(graph) && !history.redo(graph));
            assert_eq!(graph.to_value(), after, "{command:?}");
        }
        outcome
    }

    fn new_node(source: NodeSource, connection: Connection) -> Command {
        let position = Vec2::new(150.0, 0.0);
        Command::CreateNodes(vec![NewNode {
            source,
            position,
            connection,
        }])
    }

    #[test]
    fn every_command_can_be_undone_and_done_again() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let third = node(&mut graph, "Add", 0.0, 200.0);
        let context = node(&mut graph, "Pass", 0.0, 400.0);
        let block = graph.insert_block(context, "Blend", None).unwrap();
        graph.insert_block(context, "Blend", None).unwrap();
        let mat = graph.create_placemat("Mat", Vec2::ZERO, Vec2::splat(50.0));
        let infos = VariableCreationInfos::new("x", TypeHandle::FLOAT, VariableKind::Local);
        let variable = graph.create_variable(infos.clone()).unwrap();
        let group = graph.create_group("Group", &[]);
        let copied = graph.copy_elements(&[first, second]);
        let algorithm = GraphLayoutAlgorithm::Grid;
        let (start, end) = (Vec2::ZERO, Vec2::new(300.0, 0.0));
        let commands = [
            Command::Delete(vec![first, block]),
            Command::Move {
                elements: vec![first, mat],
                offset: Vec2::ONE,
            },
            Command::Resize {
                element: mat,
                position: Vec2::ONE,
                size: Vec2::splat(9.0),
            },
            Command::Paste {
                copied,
                offset: Vec2::ONE,
                own_path: None,
            },
            Command::CreatePlacemat {
                name: "New".into(),
                position: start,
                size: end,
            },
            Command::CreateStickyNote(end),
            Command::CreateWire {
                from: output(third, "out"),
                to: input(second, "b"),
                via: None,
            },
            Command::InsertReroutePoint {
                wire,
                index: 0,
                position: end,
            },
            Command::WiresToPortals(vec![PortalCut { wire, start, end }]),
            new_node(NodeSource::Class("Text".into()), Connection::None),
            new_node(
                NodeSource::Constant(TypeHandle::INT, json!(3)),
                Connection::None,
            ),
            new_node(NodeSource::NewVariable(infos.clone()), Connection::None),
            new_node(
                NodeSource::NewSubgraph(None, "Sub".into()),
                Connection::None,
            ),
            new_node(
                NodeSource::ImportedSubgraph("a.graph".into(), "a".into()),
                Connection::None,
            ),
            Command::ExtractSubgraph(vec![first, second]),
            Command::InsertBlock {
                context,
                class: "Blend".into(),
                index: Some(0),
            },
            Command::MoveBlock { block, index: 1 },
            Command::Rename {
                element: first,
                name: "Sum".into(),
            },
            Command::SetColor {
                element: first,
                color: Some(7),
            },
            Command::SetCollapsed {
                nodes: vec![first],
                collapsed: true,
            },
            Command::CreateVariable(infos),
            Command::SetVariableModifiers {
                variables: vec![variable],
                modifiers: ModifierFlags::Read,
            },
            Command::CreateGroup {
                name: "Inner".into(),
                parent: Some(group),
                index: None,
            },
            Command::MoveGroupItem {
                item: variable,
                group,
                index: None,
            },
            Command::AutoLayout {
                selection: Vec::new(),
                algorithm,
                grid: None,
            },
        ];
        let saved = graph.to_value();
        for command in &commands {
            graph.load_value(&saved);
            there_and_back(&mut graph, command);
        }
    }

    #[test]
    fn a_command_that_fails_halfway_leaves_nothing_behind() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let mut history = History::new(&graph);
        let before = graph.to_value();
        let mut refuse = |graph: &mut GraphModel, command: Command| {
            let error = run(&mut history, graph, &command).unwrap_err();
            assert_eq!(graph.to_value(), before, "{command:?}");
            assert_eq!(history.undo_name(), None);
            error
        };
        // The first wire is cut and has its portals by the time the second is not there.
        let cut = |wire| PortalCut {
            wire,
            start: Vec2::ZERO,
            end: Vec2::ZERO,
        };
        let command = Command::WiresToPortals(vec![cut(wire), cut(Uuid::new_v4())]);
        assert_eq!(refuse(&mut graph, command), CommandError::Refused);
        // The wire that was in the way is gone when the new one turns out to end at another input.
        let (from, to) = (input(second, "b"), input(second, "a"));
        refuse(
            &mut graph,
            Command::CreateWire {
                from,
                to,
                via: None,
            },
        );
        // The first node is there when the second has no class.
        let source = |class: &str| NewNode {
            source: NodeSource::Class(class.into()),
            position: Vec2::ZERO,
            connection: Connection::None,
        };
        refuse(
            &mut graph,
            Command::CreateNodes(vec![source("Add"), source("Nonsense")]),
        );
        // The group is there when its parent is not.
        let parent = Some(first);
        refuse(
            &mut graph,
            Command::CreateGroup {
                name: "G".into(),
                parent,
                index: None,
            },
        );
        assert!(graph.wire(wire).is_some());
    }

    #[test]
    fn the_graph_says_why() {
        let kind = TestGraph::default().without_portals();
        let mut graph = kind.model();
        let [first, second, wire] = pair(&mut graph);
        let mut history = History::new(&graph);
        let cut = PortalCut {
            wire,
            start: Vec2::ZERO,
            end: Vec2::ZERO,
        };
        let command = Command::WiresToPortals(vec![cut]);
        assert_eq!(
            run(&mut history, &mut graph, &command),
            Err(CommandError::Refused)
        );
        let block = Command::InsertBlock {
            context: first,
            class: "Blend".into(),
            index: None,
        };
        let error = run(&mut history, &mut graph, &block).unwrap_err();
        assert_eq!(error, CommandError::Graph(GraphError::BlockNotAccepted));
        for offset in [Vec2::NAN, Vec2::INFINITY] {
            let command = Command::Move {
                elements: vec![second],
                offset,
            };
            assert_eq!(
                run(&mut history, &mut graph, &command),
                Err(CommandError::Refused)
            );
        }
    }

    #[test]
    fn a_new_wire_takes_the_place_of_the_one_before() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let third = node(&mut graph, "Add", 0.0, 200.0);
        let (old, new) = (output(first, "out"), output(third, "out"));
        let to = input(second, "a");
        let connect = |from: &PortKey| Command::CreateWire {
            from: from.clone(),
            to: to.clone(),
            via: None,
        };
        let mut history = History::new(&graph);
        run(&mut history, &mut graph, &connect(&new)).unwrap();
        assert!(graph.wire(wire).is_none());
        assert_eq!(graph.connected_ports(&to), [&new]);
        // One that is there is left alone.
        let there = graph.wires_for_port(&to).to_vec();
        run(&mut history, &mut graph, &connect(&new)).unwrap();
        assert_eq!(graph.wires_for_port(&to), there);
        assert!(history.undo(&mut graph));
        assert_eq!(graph.connected_ports(&to), [&old]);
    }

    #[test]
    fn a_wire_to_a_part_displaces_the_one_to_the_whole() {
        let mut graph = graph();
        let places = [0.0, 200.0, 400.0].map(|x| node(&mut graph, "Place", x, 0.0));
        let add = node(&mut graph, "Add", 0.0, 200.0);
        for place in places {
            graph.set_port_expanded(&input(place, "pos"), true);
        }
        let mut history = History::new(&graph);
        let whole = input(places[1], "pos");
        let part = input(places[1], "x.pos");
        let mut connect = |from: PortKey, to: &PortKey| {
            let command = Command::CreateWire {
                from,
                to: to.clone(),
                via: None,
            };
            run(&mut history, &mut graph, &command).unwrap();
            let is_connected = |port| graph.is_connected(port);
            (is_connected(&whole), is_connected(&part))
        };
        assert_eq!(connect(output(places[0], "pos"), &whole), (true, false));
        assert_eq!(connect(output(add, "out"), &part), (false, true));
        assert_eq!(connect(output(places[0], "pos"), &whole), (true, false));
        // Its siblings bring something else.
        assert_eq!(
            connect(output(add, "out"), &input(places[2], "x.pos")),
            (true, false)
        );
    }

    #[test]
    fn a_branch_of_a_reroute_point_goes_through_it() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let third = node(&mut graph, "Add", 300.0, 200.0);
        let point = graph
            .insert_reroute_point(wire, 0, Vec2::new(150.0, 50.0))
            .unwrap();
        let mut history = History::new(&graph);

        let end = LooseEnd::of_point(&graph, point, WireSide::From).unwrap();
        assert_eq!(end.port, output(first, "out"));
        run(&mut history, &mut graph, &end.to_port(&input(third, "a"))).unwrap();
        assert_eq!(graph.wires_through(point).len(), 2);

        // Taken by its other dot, both get another source.
        let end = LooseEnd::of_point(&graph, point, WireSide::To).unwrap();
        let other = node(&mut graph, "Add", 0.0, 200.0);
        run(
            &mut history,
            &mut graph,
            &end.to_port(&output(other, "out")),
        )
        .unwrap();
        assert_eq!(graph.reroute_source(point), Some(&output(other, "out")));
        assert!(!graph.is_connected(&output(first, "out")));

        // A point that is not on the way of this output is not on the way of its wire.
        let command = Command::CreateWire {
            from: output(first, "out"),
            to: input(second, "b"),
            via: Some(point),
        };
        assert_eq!(
            run(&mut history, &mut graph, &command),
            Err(CommandError::Refused)
        );
        assert!(LooseEnd::of_point(&graph, first, WireSide::From).is_none());
    }

    #[test]
    fn dropping_a_wire_on_a_reroute_point_goes_by_the_end_that_is_held() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let point = graph.insert_reroute_point(wire, 0, Vec2::ZERO).unwrap();
        let text = node(&mut graph, "Text", 0.0, 0.0);
        let add = node(&mut graph, "Add", 0.0, 0.0);
        let on_point = |port| LooseEnd::of_port(port).to_point(&graph, point);
        assert!(matches!(
            on_point(input(add, "a")),
            Some(Command::CreateWire { from, via: Some(_), .. }) if from.node == first
        ));
        assert!(matches!(
            on_point(output(add, "out")),
            Some(Command::SetRerouteSource { source, .. }) if source.node == add
        ));
        assert!(
            on_point(output(first, "out")).is_none(),
            "it is that already"
        );
        assert!(on_point(input(text, "in")).is_none(), "another type");
        assert!(
            on_point(output(second, "out")).is_none(),
            "from a node to itself"
        );
        // Its own dot, dropped on itself.
        let own = LooseEnd::of_point(&graph, point, WireSide::From).unwrap();
        assert!(own.to_point(&graph, point).is_none());
    }

    #[test]
    fn a_node_dropped_on_a_wire_takes_its_place_if_it_fits() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let mut history = History::new(&graph);
        let on_wire =
            |class: &str| new_node(NodeSource::Class(class.into()), Connection::OnWire(wire));
        run(&mut history, &mut graph, &on_wire("Text")).unwrap();
        assert!(graph.wire(wire).is_some(), "text is no number");
        let made = run(&mut history, &mut graph, &on_wire("Add"))
            .unwrap()
            .created[0];
        assert!(graph.wire(wire).is_none());
        let ends: Vec<_> = graph
            .wires()
            .map(|wire| (wire.from.node, wire.to.node))
            .collect();
        assert_eq!(ends, [(first, made), (made, second)]);
    }

    #[test]
    fn a_node_made_for_a_loose_wire_is_connected_to_it() {
        let mut graph = graph();
        let [first, ..] = pair(&mut graph);
        let mut history = History::new(&graph);
        let mut make = |port: Option<&str>| {
            let end = LooseEnd::of_port(output(first, "out"));
            let port = port.map(str::to_owned);
            let command = new_node(
                NodeSource::Class("Add".into()),
                Connection::To { end, port },
            );
            let made = run(&mut history, &mut graph, &command).unwrap().created[0];
            ["a", "b"].map(|name| graph.is_connected(&input(made, name)))
        };
        assert_eq!(make(None), [true, false], "the first that fits");
        assert_eq!(make(Some("b")), [false, true]);
        assert_eq!(make(Some("nothing")), [false, false]);
    }

    #[test]
    fn a_paste_keeps_its_wires_and_not_the_graph_itself() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        let path = "own.graph".to_owned();
        let target = SubgraphTarget::External(path.clone());
        let own = graph
            .create_subgraph_node(target, "Own", Vec2::ZERO)
            .unwrap();
        let copied = graph.copy_elements(&[first, second, own]);
        let mut history = History::new(&graph);
        let command = Command::Paste {
            copied,
            offset: Vec2::new(0.0, 500.0),
            own_path: Some(path),
        };
        let outcome = run(&mut history, &mut graph, &command).unwrap();
        assert_eq!(
            (outcome.created.len(), outcome.skipped),
            (2, vec!["Own".to_owned()])
        );
        assert_eq!(graph.wires().count(), 2);
        assert_eq!(
            graph.position(outcome.created[1]),
            Some(Vec2::new(300.0, 500.0))
        );
    }
}
