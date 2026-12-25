//! `gui/itemlibrary/` — the window to pick a node from, for [`Request::Library`] and
//! [`Request::BlockLibrary`].
//!
//! The window is [`ItemLibraryPanel`], as in Java since the search, the keys and the description moved
//! there. What is here is what is in it: the nodes a graph offers, in the folders [they
//! say](crate::nodegraph::Node::group), the contexts, the constants, or the blocks of one context, and
//! what becomes of the one that is picked.
//!
//! # The items
//!
//! Are an enum, [`LibraryItem`]. In Java they are five classes, a creator function in one of them, and
//! a mutable `data` that is filled in when an item is selected and cleared when it is not, to carry the
//! port over to the command. An item here says what it is, and [`LibraryItem::command`] makes a command
//! of that and of what the library was opened for.
//!
//! # Nodes nobody made
//!
//! Which ports of a node fit the wire is known when the node is defined, so Java makes one of each, as
//! an orphan, and keeps them in a map until the window closes. [`GraphModel::instantiate`] does that
//! here, and the [`Shelf`] does it once for each class, when it is put together.
//!
//! A shelf lives as long as one window. In Java there is one window for the life of the view, and half
//! of the class is putting the ports under the nodes when it opens and taking them out again when it
//! closes. What the user did to that window, how large it and its descriptions are, the canvas keeps.
//!
//! **Deviation.** A wire that hangs from a reroute point is only offered what fits all that is on the
//! other side of it. Java looks at one of them, and the graph then refuses.

use std::rc::Rc;

use glam::Vec2;
use uuid::Uuid;

use super::canvas::{GraphView, Request};
use super::command::{Command, Connection, LooseEnd, NewNode, NodeSource};
use super::element::GraphCanvas;
use super::link::CanvasLink;
use crate::gui::texture::Icons;
use crate::gui::ui::elements::Toolkit;
use crate::gui::ui::elements::library::{
    ILibraryItem, ItemLibraryPanel, LibraryHooks, LibraryNode,
};
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::tree_list::TreeList;
use crate::gui::ui::style::values::Texture;
use crate::gui::ui::util::{ITreeNode, TreeBuilder};
use crate::gui::ui::widget::UIElement;
use crate::nodegraph::definition::{NodeRole, NodeType};
use crate::nodegraph::graph::GraphModel;
use crate::nodegraph::node::{NodeKind, NodeModel};
use crate::nodegraph::port::{PortConnectorUi, PortModel};
use crate::nodegraph::types::{Constant, TypeHandle};
use crate::nodegraph::wire::WireSide;

/// `ItemLibraryItem` and the classes on top of it.
#[derive(Clone, Debug, PartialEq)]
pub enum LibraryItem {
    /// The root of a tree, by a translation key.
    Heading(&'static str),
    /// A folder, by the way to it: `math/vector`.
    Folder(String),
    /// `NodeModelLibraryItem` — a node.
    Node {
        /// Its class.
        class: String,
        /// The folder it is in. Empty for none.
        group: String,
    },
    /// `NodeModelLibraryItem`, as `loadConstants` makes one.
    Constant {
        /// Its type.
        data_type: TypeHandle,
        /// `getFriendlyName`.
        name: String,
    },
    /// `BlockLibraryItem` — a block, by its class.
    Block(String),
    /// `PortLibraryItem` — one port of a node, to connect the wire to.
    Port {
        /// `owner`.
        owner: Box<LibraryItem>,
        /// Its unique name.
        name: String,
        /// `getDisplayName`.
        title: String,
        /// Of its type.
        color: i32,
        /// `getConnectorUI`.
        connector: PortConnectorUi,
    },
}

impl ILibraryItem for LibraryItem {
    fn icon(&self) -> Texture {
        let (name, color) = match self {
            Self::Folder(_) => ("folder", None),
            Self::Port {
                connector, color, ..
            } => (connector.icon(false), Some(*color)),
            _ => ("node", None),
        };
        let icon = Icons::get(name).unwrap_or_default();
        Texture {
            color: color.or(icon.color),
            ..icon
        }
    }

    fn display_name(&self) -> Text {
        self.name().into()
    }

    fn searchable_name(&self) -> String {
        match self {
            Self::Constant { data_type, .. } => data_type.identification().to_owned(),
            Self::Port { name, .. } => name.clone(),
            _ => self.name().to_owned(),
        }
    }
}

impl LibraryItem {
    fn name(&self) -> &str {
        match self {
            Self::Heading(key) => key,
            Self::Folder(path) => path.rsplit('/').next().unwrap_or(path),
            Self::Node { class, .. } | Self::Block(class) => class,
            Self::Constant { name, .. } => name,
            Self::Port { title, .. } => title,
        }
    }

    /// `ownerItem` — the entry it belongs to: that of a port is its node.
    pub fn owner(&self) -> &Self {
        match self {
            Self::Port { owner, .. } => owner,
            other => other,
        }
    }

    fn source(&self, graph: &GraphModel) -> Option<NodeSource> {
        match self {
            Self::Node { class, .. } => Some(NodeSource::Class(class.clone())),
            Self::Constant { data_type, .. } => {
                let value = graph.graph().types().default_value(data_type);
                Some(NodeSource::Constant(data_type.clone(), value))
            }
            Self::Port { owner, .. } => owner.source(graph),
            _ => None,
        }
    }

    /// `prepareSelectedItemData`, and what is done with that — the command that does what `request` was
    /// about with this item. `None` when the two have nothing to do with each other.
    pub fn command(&self, graph: &GraphModel, request: &Request) -> Option<Command> {
        match (self, request) {
            (Self::Block(class), Request::BlockLibrary(context)) => Some(Command::InsertBlock {
                context: *context,
                class: class.clone(),
                index: None,
            }),
            (_, Request::Library { position, end }) => {
                let port = match self {
                    Self::Port { name, .. } => Some(name.clone()),
                    _ => None,
                };
                let connection = end.clone().map(|end| Connection::To { end, port });
                Some(Command::CreateNodes(vec![NewNode {
                    source: self.source(graph)?,
                    position: *position,
                    connection: connection.unwrap_or_default(),
                }]))
            }
            _ => None,
        }
    }
}

/// `normalizeGroup` — the parts of a way without blanks around them, and without empty ones.
fn folders(group: &str) -> Vec<&str> {
    let parts = group.split('/').map(str::trim);
    parts.filter(|part| !part.is_empty()).collect()
}

/// An entry, and the ports of it the wire could go to.
type Entry = (LibraryItem, Vec<PortModel>);

/// What is in the library, for as long as it is open.
#[derive(Default)]
pub struct Shelf {
    /// `constantTree`, `contextTree` and `nodeTree`, or `blockTree` alone. Those with nothing in them
    /// are left out.
    pub trees: Vec<LibraryNode<LibraryItem>>,
    /// `recommendationTree` — the entries that fit the wire, the likeliest first.
    pub recommended: Option<LibraryNode<LibraryItem>>,
    /// What the window is called.
    pub title: String,
}

impl Shelf {
    /// `showBlocksForContext` — the blocks a context takes.
    pub fn of_blocks(graph: &GraphModel, context: Uuid) -> Self {
        let mut blocks = TreeBuilder::new(LibraryItem::Heading("graph.library.blocks"));
        for class in graph.support_blocks(context) {
            blocks.leaf(LibraryItem::Block(class.to_owned()), ());
        }
        let trees = [blocks].into_iter().filter(|tree| !tree.is_empty());
        Self {
            trees: trees.map(TreeBuilder::build).collect(),
            recommended: None,
            title: "graph.add_block".to_owned(),
        }
    }

    /// `onLoadGraph`, `show` and `showWithNodesFitPort` — everything the graph offers. With the end of
    /// a wire, every node has the ports under it that the wire can go to.
    pub fn of_nodes(view: &GraphView, graph: &GraphModel, end: Option<&LooseEnd>) -> Self {
        let entries = |items: Vec<(LibraryItem, NodeKind)>| -> Vec<Entry> {
            let with_ports = |(item, kind): (LibraryItem, NodeKind)| {
                let ports = end.map(|end| fitting_ports(graph, kind, end));
                (item, ports.unwrap_or_default())
            };
            items.into_iter().map(with_ports).collect()
        };
        let classes = |role: NodeRole| {
            let nodes = graph.graph().library_support_nodes().iter();
            let nodes = nodes.filter(|node| node.role == role).map(|node| {
                let item = LibraryItem::Node {
                    class: node.name.clone(),
                    group: folders(node.node.group()).join("/"),
                };
                (item, NodeKind::of(node.clone()))
            });
            entries(nodes.collect())
        };
        let types = graph.graph().types();
        let constants = graph.library_support_types().into_iter().map(|data_type| {
            let name = types.friendly_name(&data_type).to_owned();
            let kind = NodeKind::Constant(Constant::new(data_type.clone(), types));
            (LibraryItem::Constant { data_type, name }, kind)
        });
        let (constants, contexts, nodes) = (
            entries(constants.collect()),
            classes(NodeRole::Context),
            classes(NodeRole::Plain),
        );
        let trees = [
            ("graph.library.constants", &constants),
            ("graph.library.contexts", &contexts),
            ("graph.library.nodes", &nodes),
        ];
        let trees = trees.into_iter().filter(|(_, entries)| !entries.is_empty());
        let recommended = end.and_then(|end| {
            // In the order Java goes through the trees in.
            let all = [&constants, &nodes, &contexts].into_iter().flatten();
            recommend(view, graph, end, all.collect())
        });
        Self {
            trees: trees
                .map(|(key, entries)| tree_of(view, key, entries))
                .collect(),
            recommended,
            title: "graph.commands.add_node".to_owned(),
        }
    }
}

/// `getCompatiblePorts` — the ports a node of that kind would have for the wire.
fn fitting_ports(graph: &GraphModel, kind: NodeKind, end: &LooseEnd) -> Vec<PortModel> {
    let node = graph.instantiate(NodeModel::new(kind));
    // What a point leads to has to be content with another source, all of it.
    let others: Vec<_> = match end.point {
        Some((point, WireSide::To)) => {
            let wires = graph.wires_through(point).into_iter();
            wires
                .filter_map(|wire| graph.port(&graph.wire(wire)?.to))
                .collect()
        }
        _ => graph.port(&end.port).into_iter().collect(),
    };
    if others.is_empty() {
        return Vec::new();
    }
    let ports = node.ports(end.port.direction.opposite()).iter();
    let fitting = ports.filter(|port| others.iter().all(|other| graph.fits(other, port)));
    fitting.cloned().collect()
}

/// `addNodeLibraryItem`, for all of them, and `ensurePortChildren`.
fn tree_of(view: &GraphView, key: &'static str, entries: &[Entry]) -> LibraryNode<LibraryItem> {
    let mut tree = TreeBuilder::new(LibraryItem::Heading(key));
    for (item, ports) in entries {
        let group = match item {
            LibraryItem::Node { group, .. } => folders(group),
            _ => Vec::new(),
        };
        let way = (1..=group.len()).map(|depth| LibraryItem::Folder(group[..depth].join("/")));
        tree.dive_branch(way.collect::<Vec<_>>(), |tree| {
            add_entry(view, tree, item, ports)
        });
    }
    tree.build()
}

fn add_entry(
    view: &GraphView,
    tree: &mut TreeBuilder<LibraryItem, ()>,
    item: &LibraryItem,
    ports: &[PortModel],
) {
    tree.leaf(item.clone(), ());
    let node = tree.current().child(item);
    for port in ports.iter().filter(|_| node.is_some()) {
        let port = LibraryItem::Port {
            owner: Box::new(item.clone()),
            name: port.key.name.clone(),
            title: port.title().to_owned(),
            color: view.type_color(&port.data_type),
            connector: port.connector,
        };
        if let Some(node) = &node {
            node.create_child(port);
        }
    }
}

/// `setPortRecommendation` — every entry the wire can go to: first those that take exactly its type and
/// are in the folder of the node it comes from, then the rest of those of its type, then the rest of
/// that folder, and then the rest. Within each they stay in order.
fn recommend(
    view: &GraphView,
    graph: &GraphModel,
    end: &LooseEnd,
    entries: Vec<&Entry>,
) -> Option<LibraryNode<LibraryItem>> {
    let data_type = &graph.port(&end.port)?.data_type;
    let class = graph.node(end.port.node)?.kind.node_type();
    let own = class.map_or_else(String::new, |class| folders(class.node.group()).join("/"));
    let rank = |(item, ports): &Entry| {
        let is_same_type = ports.iter().any(|port| port.data_type == *data_type);
        let is_same_group = match item {
            LibraryItem::Node { group, .. } => !own.is_empty() && *group == own,
            _ => false,
        };
        (!is_same_type, !is_same_group)
    };
    let mut fitting = entries;
    fitting.retain(|(_, ports)| !ports.is_empty());
    fitting.sort_by_key(|entry| rank(entry));
    let mut tree = TreeBuilder::new(LibraryItem::Heading("graph.library.recommendation"));
    for (item, ports) in fitting {
        add_entry(view, &mut tree, item, ports);
    }
    (!tree.is_empty()).then(|| tree.build())
}

/// `Node.createDescriptionUI` — what to show beside a node while it is selected.
pub type Describe = Rc<dyn Fn(&NodeType) -> Option<UIElement>>;

/// The methods `ItemLibrary` overrides.
struct Hooks {
    classes: Vec<NodeType>,
    describe: Option<Describe>,
}

impl LibraryHooks<LibraryItem> for Hooks {
    fn group(&self) -> LibraryItem {
        LibraryItem::Heading("")
    }

    /// A node can be picked although it has its ports under it.
    fn is_decidable(&self, node: &LibraryNode<LibraryItem>) -> bool {
        let is_entry = matches!(
            node.key(),
            LibraryItem::Node { .. } | LibraryItem::Constant { .. }
        );
        is_entry || node.is_leaf() && !matches!(node.key(), LibraryItem::Heading(_))
    }

    fn is_entry(&self, item: &LibraryItem) -> bool {
        !matches!(item, LibraryItem::Port { .. })
    }

    /// A click selects a node, and its ports are behind the arrow or a right click.
    fn expands_on_click(&self, node: &LibraryNode<LibraryItem>) -> bool {
        matches!(node.key(), LibraryItem::Heading(_) | LibraryItem::Folder(_))
    }

    fn describe(&self, item: &LibraryItem) -> Option<UIElement> {
        let (LibraryItem::Node { class, .. } | LibraryItem::Block(class)) = item.owner() else {
            return None;
        };
        let class = self.classes.iter().find(|node| node.name == *class)?;
        self.describe.as_ref()?(class)
    }
}

/// The library, as [`open`] makes it.
pub type LibraryPanel = ItemLibraryPanel<LibraryItem>;

/// `showWithNodesFitPort`, `showBlocksForContext` and `show` — opens the library `request` asks for,
/// and does what it was about with whatever is picked. `describe` has something to say about a node, if
/// there is anything.
///
/// `None` for any other request, and when the canvas is in no UI. Nobody has to hold what is returned.
pub fn open(
    kit: &Toolkit,
    canvas: &UIElement,
    request: &Request,
    describe: Option<Describe>,
) -> Option<UIElement> {
    let link = CanvasLink::new(canvas)?;
    let ui = canvas.ui()?;
    let lang = kit.game.localization();
    let (shelf, classes) = link.with(|view, graph| {
        let shelf = match request {
            Request::Library { end, .. } => {
                let mut shelf = Shelf::of_nodes(view, graph, end.as_ref());
                let port = end.as_ref().and_then(|end| graph.port(&end.port));
                if let Some(port) = port {
                    let name = graph.graph().types().friendly_name(&port.data_type);
                    let name = lang.get(name).unwrap_or(name);
                    shelf.title = lang.format("graph.library.choose", &[&name]);
                }
                shelf
            }
            Request::BlockLibrary(context) => Shelf::of_blocks(graph, *context),
            _ => return None,
        };
        let host = graph.graph();
        let classes = host
            .support_nodes()
            .iter()
            .chain(host.library_support_nodes());
        Some((shelf, classes.cloned().collect()))
    })??;
    let at: Vec2 = match request {
        Request::Library { position, .. } => link.to_ui(*position)?,
        _ => ui.pointer(),
    };
    let panel = LibraryPanel::new(kit, Hooks { classes, describe });
    let look = &canvas.widget::<GraphCanvas>()?.library_look;
    let element = kit.element(panel.with_look(look));
    let panel = element.widget::<LibraryPanel>()?;
    for (label, text) in [
        (&panel.title, shelf.title.as_str()),
        (&panel.tail, "graph.double_click_add"),
    ] {
        if let Some(label) = label.widget::<TextElement>() {
            label.set_text(text);
        }
    }
    let is_of_blocks = matches!(request, Request::BlockLibrary(_));
    for root in shelf.trees {
        let tree = panel.add_tree();
        if let Some(tree) = tree.widget::<TreeList<LibraryNode<LibraryItem>>>() {
            tree.set_root(Some(root.clone()));
            tree.set_expanded(&root, is_of_blocks);
        }
    }
    let request = request.clone();
    let is_open = panel.show(&ui, at, move |picked| {
        let Some(picked) = picked else {
            return;
        };
        let command = link.with(|_, graph| picked.command(graph, &request));
        if let Some(command) = command.flatten() {
            link.dispatch(command);
        }
    });
    if !is_open {
        return None;
    }
    // After it is open, for opening it puts away what was recommended before.
    panel.recommend(shelf.recommended);
    Some(element)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::fixture::{Desk, graph, input, middle, node, output, plain_view, rich_graph};
    use super::*;

    /// The names in a tree, a level in for each folder.
    fn names(root: &LibraryNode<LibraryItem>) -> Vec<String> {
        let nodes = root.flatten().into_iter();
        let name = |node: LibraryNode<LibraryItem>| {
            format!("{}{}", "  ".repeat(node.depth()), node.key().name())
        };
        nodes.map(name).collect()
    }

    #[test]
    fn a_shelf_has_what_the_graph_offers_in_folders() {
        let graph = rich_graph();
        let shelf = Shelf::of_nodes(&plain_view(&graph), &graph, None);
        let trees: Vec<_> = shelf.trees.iter().map(names).collect();
        assert_eq!(trees.len(), 3);
        assert_eq!(trees[1], ["graph.library.contexts", "  Pass"]);
        assert_eq!(
            trees[2],
            [
                "graph.library.nodes",
                "  Add",
                "  Text",
                "  Step",
                "  Place",
                "  math",
                "    vector",
                "      Rich",
                "  Bare"
            ],
            "and no blocks"
        );
        assert!(trees[0].contains(&"  float".to_owned()), "{:?}", trees[0]);
        assert!(shelf.recommended.is_none());
    }

    #[test]
    fn a_wire_is_offered_what_it_fits_the_likeliest_first() {
        let mut graph = rich_graph();
        let rich = node(&mut graph, "Rich", 0.0, 0.0);
        let end = LooseEnd::of_port(input(rich, "in"));
        let shelf = Shelf::of_nodes(&plain_view(&graph), &graph, Some(&end));
        // Into an input goes what has an output: Rich has none, and a text is no number.
        let recommended = names(&shelf.recommended.unwrap());
        assert_eq!(recommended[0], "graph.library.recommendation");
        assert!(recommended.contains(&"  Add".to_owned()));
        assert!(recommended.contains(&"    out".to_owned()));
        assert!(
            !recommended
                .iter()
                .any(|name| name.trim() == "Text" || name.trim() == "Rich")
        );

        let add = node(&mut graph, "Add", 0.0, 0.0);
        let end = LooseEnd::of_port(output(add, "out"));
        let shelf = Shelf::of_nodes(&plain_view(&graph), &graph, Some(&end));
        let recommended = names(&shelf.recommended.unwrap());
        assert_eq!(
            recommended[1..],
            [
                "  Add", "    a", "    b", "  Place", "    x", "    y", "  Rich", "    in"
            ],
            "the parts of a colour are numbers, too"
        );
        // From a node in a folder, those in there are first.
        assert_eq!(folders(" math //vector/"), ["math", "vector"]);
    }

    #[test]
    fn a_wire_from_a_point_is_offered_what_fits_all_of_it() {
        let mut graph = graph();
        let source = node(&mut graph, "Add", 0.0, 0.0);
        let target = node(&mut graph, "Add", 300.0, 0.0);
        let wire = graph
            .create_wire(&output(source, "out"), &input(target, "a"))
            .unwrap();
        let point = graph
            .insert_reroute_point(wire, 0, Vec2::new(200.0, 0.0))
            .unwrap();
        let end = LooseEnd::of_point(&graph, point, WireSide::To).unwrap();
        let kind = |name: &str| {
            let host = graph.graph();
            let mut nodes = host.support_nodes().iter();
            NodeKind::of(nodes.find(|node| node.name == name).unwrap().clone())
        };
        let ports = |name| fitting_ports(&graph, kind(name), &end).len();
        assert_eq!((ports("Add"), ports("Text")), (1, 0));
    }

    #[test]
    fn what_is_picked_becomes_a_command() {
        let mut graph = rich_graph();
        let add = node(&mut graph, "Add", 0.0, 0.0);
        let context = node(&mut graph, "Pass", 0.0, 0.0);
        let request = Request::Library {
            position: Vec2::ONE,
            end: Some(LooseEnd::of_port(output(add, "out"))),
        };
        let owner = LibraryItem::Node {
            class: "Add".into(),
            group: String::new(),
        };
        let port = LibraryItem::Port {
            owner: Box::new(owner.clone()),
            name: "b".into(),
            title: "b".into(),
            color: 0,
            connector: PortConnectorUi::DEFAULT,
        };
        let Some(Command::CreateNodes(nodes)) = port.command(&graph, &request) else {
            panic!("no node");
        };
        let Connection::To { port: named, .. } = &nodes[0].connection else {
            panic!("no wire");
        };
        assert_eq!(named.as_deref(), Some("b"));
        let block = LibraryItem::Block("Blend".into());
        assert!(block.command(&graph, &request).is_none(), "it is no node");
        let request = Request::BlockLibrary(context);
        assert!(matches!(
            block.command(&graph, &request),
            Some(Command::InsertBlock { .. })
        ));
        assert!(owner.command(&graph, &request).is_none());
        assert!(
            LibraryItem::Folder("a".into())
                .command(&graph, &request)
                .is_none()
        );
        let shelf = Shelf::of_blocks(&graph, context);
        assert_eq!(names(&shelf.trees[0])[1..], ["  Blend"]);
        assert!(Shelf::of_blocks(&graph, add).trees.is_empty());
        assert_eq!(
            graph.graph().types().default_value(&TypeHandle::INT),
            json!(0)
        );
    }

    #[test]
    fn a_node_is_picked_and_connected() {
        let mut graph = rich_graph();
        let add = node(&mut graph, "Add", 0.0, 0.0);
        let desk = Desk::new(graph);
        let asked = Rc::new(std::cell::Cell::new(0));
        let slot = Rc::clone(&asked);
        let describe: Describe = Rc::new(move |_| {
            slot.set(slot.get() + 1);
            None
        });
        let request = Request::Library {
            position: Vec2::new(300.0, 50.0),
            end: Some(LooseEnd::of_port(output(add, "out"))),
        };
        assert!(open(&desk.kit, &desk.canvas, &Request::Rename(add), None).is_none());
        let element = open(&desk.kit, &desk.canvas, &request, Some(describe)).unwrap();
        desk.tick();
        assert_eq!(element.position(), Vec2::new(300.0, 50.0));
        let panel = element.widget::<LibraryPanel>().unwrap();
        let list = panel
            .recommended
            .widget::<TreeList<LibraryNode<LibraryItem>>>()
            .unwrap();
        let find = |name: &str| {
            let rows = list.rows().into_iter();
            rows.into_iter()
                .find(|(node, _)| node.key().name() == name)
                .unwrap()
        };
        // Its ports are behind a right click, and a left one selects it.
        let (entry, row) = find("Add");
        desk.click(middle(&row));
        assert_eq!(panel.selected().as_ref(), Some(entry.key()));
        assert!(!list.is_expanded(&entry) && asked.get() == 1);
        assert!(list.set_expanded(&entry, true));
        desk.tick();
        let (_, row) = find("b");
        desk.click(middle(&row));
        desk.click(middle(&row));
        assert!(element.parent().is_none(), "it closed");
        desk.with(|_, graph| {
            let made = graph.nodes().last().unwrap();
            assert_eq!(made.settings.position, Vec2::new(300.0, 50.0));
            assert_eq!(
                graph.connected_ports(&output(add, "out")),
                [&input(made.uid, "b")]
            );
        });
    }

    #[test]
    fn a_block_is_picked_for_its_context() {
        let mut graph = graph();
        let context = node(&mut graph, "Pass", 0.0, 0.0);
        let desk = Desk::new(graph);
        let blocks = || desk.with(|_, graph| graph.node(context).unwrap().kind.blocks().len());
        let request = Request::BlockLibrary(context);
        let element = open(&desk.kit, &desk.canvas, &request, None).unwrap();
        desk.tick();
        let panel = element.widget::<LibraryPanel>().unwrap();
        let items: Vec<_> = panel
            .items()
            .iter()
            .map(|item| item.name().to_owned())
            .collect();
        assert_eq!(items, ["Blend"]);
        panel.hide();
        assert_eq!(blocks(), 0, "nothing was picked");
        open(&desk.kit, &desk.canvas, &request, None).unwrap();
        desk.tick();
        for key in [264, 264, 257] {
            desk.key(key);
        }
        assert_eq!(blocks(), 1);
        // What the graph refuses is told to whoever listens, and does no harm.
        desk.with(|view, _| view.read_only = true);
        open(&desk.kit, &desk.canvas, &request, None).unwrap();
        desk.tick();
        for key in [264, 264, 257] {
            desk.key(key);
        }
        assert_eq!(blocks(), 1);
    }
}
