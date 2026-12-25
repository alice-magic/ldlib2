//! `GraphView.createMenu` — what a right click offers.
//!
//! In Java an entry of the menu closes over the view and the graph. Here it is a [`MenuChoice`], a value
//! that says what was chosen, and [`GraphView::choose`] does it. The menu itself is the tree every other
//! menu is made of, so whatever shows those shows this.
//!
//! First comes what is always there, then what everything selected has in common, by
//! [`contextual_menu_items`](GraphModel::contextual_menu_items), and then what is for wires, contexts and
//! blocks.
//!
//! **Deviations.**
//!
//! - *Create placemat* is there once. In Java it is there twice with something selected.
//! - Entries that Java makes and leaves without an action, six of them, are not made. Nor is one that
//!   would do nothing: cutting into portals where there are none, or disconnecting what is not connected.
//! - The kinds of subgraph on offer are those the graph [accepts](crate::nodegraph::Graph::subgraph_types).
//!   Java goes through the resources of the editor around it and asks for each.

use std::rc::Rc;

use glam::Vec2;
use uuid::Uuid;

use super::canvas::{CopiedElements, GraphView, Request};
use super::command::{Command, CommandError, Connection, NewNode, NodeSource};
use super::layout::GraphLayoutAlgorithm;
use super::wire::WireRouteStyle;
use crate::gui::ui::elements::Game;
use crate::gui::ui::style::values::Texture;
use crate::gui::ui::util::{MenuBuilder, MenuKey, MenuNode};
use crate::nodegraph::element::{Capabilities, ContextualMenuItem};
use crate::nodegraph::graph::{ElementRef, GraphModel};

/// An entry of the menu that was chosen.
#[derive(Clone, Debug)]
pub enum MenuChoice {
    /// Do that.
    Do(Command),
    /// Ask whoever is around the canvas for it.
    Ask(Request),
    /// `deleteSelectedElements`.
    Delete,
    /// `cutSelectedElements`.
    Cut,
    /// `copySelectedElements`.
    Copy,
    /// `duplicateSelectedElements`.
    Duplicate,
    /// `pasteElementsAt` this place on the canvas.
    Paste(Vec2),
    /// `fitGraphChildren`, for the selection.
    FrameSelection,
    /// `setWireRouteStyle`.
    SetWireStyle(WireRouteStyle),
}

impl GraphView {
    /// `createMenu` — the menu for a click `at` that place on screen. `choose` is called with what is
    /// chosen, and should end in [`GraphView::choose`]. Empty when the graph is only shown.
    pub fn menu(
        &self,
        graph: &GraphModel,
        at: Vec2,
        game: &dyn Game,
        choose: impl Fn(MenuChoice) + 'static,
    ) -> MenuNode {
        let choose: Rc<dyn Fn(MenuChoice)> = Rc::new(choose);
        let mut menu = Entries(MenuBuilder::default(), choose);
        if self.read_only {
            return menu.0.build();
        }
        let at = self.snap_point(self.viewport.to_canvas(at));
        self.add_creating(graph, at, game, &mut menu);
        menu.0.cross_line();
        let selection = self.selection();
        menu.0.branch("graph.auto_layout", |inner| {
            for algorithm in GraphLayoutAlgorithm::ALL {
                let command = Command::AutoLayout {
                    selection: selection.to_vec(),
                    algorithm,
                    grid: self.preferences.grid(),
                };
                let choice = MenuChoice::Do(command);
                leaf(inner, &menu.1, algorithm.translation_key(), choice);
            }
        });
        menu.0.branch("graph.wire_style", |inner| {
            for style in WireRouteStyle::ALL {
                let is_chosen = style == self.preferences.wire_style;
                let icon = is_chosen.then(|| Texture::parse("icon(check)")).flatten();
                let key = (icon.unwrap_or_default(), style.translation_key());
                leaf(inner, &menu.1, key, MenuChoice::SetWireStyle(style));
            }
        });
        menu.0.cross_line();
        for item in common_items(graph, selection) {
            if let Some(choice) = self.choice(graph, item.name) {
                menu.leaf(item.name, choice);
            }
        }
        self.add_wires(graph, at, &mut menu);
        add_blocks(graph, selection, &mut menu);
        menu.0.build()
    }

    /// What is there whatever is selected.
    fn add_creating(&self, graph: &GraphModel, at: Vec2, game: &dyn Game, menu: &mut Entries) {
        let library = Request::Library {
            position: at,
            end: None,
        };
        menu.leaf("graph.commands.add_node", MenuChoice::Ask(library));
        let host = graph.graph();
        let kinds = host.subgraph_types().into_iter();
        let others: Vec<_> = kinds.filter(|kind| kind.name() != host.name()).collect();
        if host.allow_subgraph_creation() && !others.is_empty() {
            menu.0
                .branch("graph.commands.create_foreign_local_subgraph", |inner| {
                    for kind in &others {
                        let name = kind.name().to_owned();
                        let node = NewNode {
                            source: NodeSource::NewSubgraph(Some(name.clone()), name.clone()),
                            position: at,
                            connection: Connection::None,
                        };
                        let command = Command::CreateNodes(vec![node]);
                        leaf(inner, &menu.1, name.as_str(), MenuChoice::Do(command));
                    }
                });
        }
        let note = Command::CreateStickyNote(at);
        menu.leaf(
            ContextualMenuItem::CREATE_STICKY_NOTE.name,
            MenuChoice::Do(note),
        );
        let mat = self.placemat_command(graph, at);
        menu.leaf(CREATE_PLACEMAT, MenuChoice::Do(mat));
        let copied = serde_json::from_str::<CopiedElements>(&game.clipboard());
        if copied.is_ok_and(|copied| graph.can_paste(&copied.elements)) {
            menu.leaf("graph.paste", MenuChoice::Paste(at));
        }
    }

    /// `bindMenuItemAction` — what an entry that everything selected has does now. `None` leaves it out.
    fn choice(&self, graph: &GraphModel, name: &str) -> Option<MenuChoice> {
        type C = Capabilities;
        let selection = self.selection();
        let all_have = |capability| {
            let mut selection = selection.iter();
            selection.all(|uid| graph.capabilities(*uid).has(capability))
        };
        let only = |capability| match selection {
            [only] if all_have(capability) => Some(*only),
            _ => None,
        };
        let can_copy = || all_have(C::COPIABLE) && !self.copyable(graph).is_empty();
        let nodes = || selection.iter().filter_map(|uid| graph.node(*uid));
        match name {
            "graph.delete" => all_have(C::DELETABLE).then_some(MenuChoice::Delete),
            "graph.cut" => (can_copy() && all_have(C::DELETABLE)).then_some(MenuChoice::Cut),
            "graph.copy" => can_copy().then_some(MenuChoice::Copy),
            "graph.duplicate" => can_copy().then_some(MenuChoice::Duplicate),
            "graph.frame_selection" => Some(MenuChoice::FrameSelection),
            "graph.rename" => {
                let request = Request::Rename(only(C::RENAMABLE)?);
                Some(MenuChoice::Ask(request))
            }
            "graph.color_picker" => {
                let request = Request::PickColor(only(C::COLORABLE)?);
                Some(MenuChoice::Ask(request))
            }
            "graph.create_subgraph_from_selection" => {
                let can_go = |uid: &Uuid| match graph.element(*uid) {
                    Some(ElementRef::Node(_)) => graph.capabilities(*uid).has(C::COPIABLE),
                    Some(ElementRef::Wire(_) | ElementRef::Placemat(_)) => true,
                    Some(ElementRef::StickyNote(_)) => true,
                    _ => false,
                };
                let is_allowed = graph.graph().allow_subgraph_creation();
                let command = Command::ExtractSubgraph(selection.to_vec());
                (is_allowed && selection.iter().all(can_go)).then_some(MenuChoice::Do(command))
            }
            "graph.disconnect_all_wires" => {
                let mut wires: Vec<_> = nodes()
                    .flat_map(|node| graph.connected_wires(node.uid))
                    .collect();
                wires.sort_unstable();
                wires.dedup();
                (!wires.is_empty()).then_some(MenuChoice::Do(Command::Delete(wires)))
            }
            "graph.toggle_collapse" => {
                let foldable: Vec<_> = nodes()
                    .filter(|node| graph.capabilities(node.uid).has(C::COLLAPSIBLE))
                    .collect();
                // The first decides, so that all of them end up the same.
                let collapsed = !foldable.first()?.settings.collapsed;
                let nodes = foldable.iter().map(|node| node.uid).collect();
                Some(MenuChoice::Do(Command::SetCollapsed { nodes, collapsed }))
            }
            _ => None,
        }
    }

    /// `appendWireMenuItems`, when there are only wires.
    fn add_wires(&self, graph: &GraphModel, at: Vec2, menu: &mut Entries) {
        let wires = self.selection();
        if wires.is_empty() || !wires.iter().all(|uid| graph.wire(*uid).is_some()) {
            return;
        }
        if let [wire] = wires {
            let command = self.bend(graph, *wire, at);
            menu.leaf(
                "graph.commands.insert_reroute_point",
                MenuChoice::Do(command),
            );
        }
        let cuts = self.portal_cuts(graph, wires);
        if graph.graph().allow_portal_creation() && !cuts.is_empty() {
            let command = Command::WiresToPortals(cuts);
            menu.leaf(command.name(), MenuChoice::Do(command.clone()));
        }
    }

    /// Does what was chosen from [`GraphView::menu`].
    pub fn choose(
        &mut self,
        graph: &mut GraphModel,
        choice: MenuChoice,
        game: &dyn Game,
    ) -> Result<(), CommandError> {
        match choice {
            MenuChoice::Do(command) => self.dispatch(graph, command).map(drop),
            MenuChoice::Ask(request) => {
                self.request(request);
                Ok(())
            }
            MenuChoice::Delete => self.delete_selection(graph),
            MenuChoice::Cut => self.execute(graph, "cut", game).map(drop),
            MenuChoice::Copy => self.execute(graph, "copy", game).map(drop),
            MenuChoice::Duplicate => self.duplicate(graph),
            MenuChoice::Paste(at) => {
                let copied = serde_json::from_str(&game.clipboard());
                self.paste(graph, copied.map_err(|_| CommandError::Refused)?, Some(at))
            }
            MenuChoice::FrameSelection => {
                self.frame_selection(graph);
                Ok(())
            }
            MenuChoice::SetWireStyle(style) => {
                self.preferences.wire_style = style;
                Ok(())
            }
        }
    }
}

const CREATE_PLACEMAT: &str = "graph.create_placemat";

/// A menu being made, and what its entries call.
struct Entries(MenuBuilder, Rc<dyn Fn(MenuChoice)>);

impl Entries {
    fn leaf(&mut self, key: impl Into<MenuKey>, choice: MenuChoice) {
        leaf(&mut self.0, &self.1, key, choice);
    }
}

fn leaf(
    menu: &mut MenuBuilder,
    choose: &Rc<dyn Fn(MenuChoice)>,
    key: impl Into<MenuKey>,
    choice: MenuChoice,
) {
    let choose = Rc::clone(choose);
    menu.leaf(key, move || choose(choice.clone()));
}

/// `getCommonMenuItems` — what each of these has, in the order of the menu.
fn common_items(graph: &GraphModel, elements: &[Uuid]) -> Vec<ContextualMenuItem> {
    let mut lists = elements.iter().map(|uid| graph.contextual_menu_items(*uid));
    let mut common = lists.next().unwrap_or_default();
    for list in lists {
        common.retain(|item| list.contains(item));
    }
    common.sort_by_key(|item| item.priority);
    common
}

/// `appendContextBlockMenuItems`, for a context or a block by itself.
fn add_blocks(graph: &GraphModel, selection: &[Uuid], menu: &mut Entries) {
    let [only] = *selection else {
        return;
    };
    if !graph.support_blocks(only).is_empty() {
        menu.leaf(
            "graph.add_block",
            MenuChoice::Ask(Request::BlockLibrary(only)),
        );
    }
    let context = graph.node(only).and_then(|node| node.kind.context());
    let blocks = context.and_then(|context| graph.node(context));
    let blocks = blocks.map_or(&[][..], |context| context.kind.blocks());
    let Some(at) = blocks.iter().position(|block| *block == only) else {
        return;
    };
    let to = |index| MenuChoice::Do(Command::MoveBlock { block: only, index });
    if at > 0 {
        menu.leaf("graph.move_block_up", to(at - 1));
    }
    if at + 1 < blocks.len() {
        menu.leaf("graph.move_block_down", to(at + 1));
    }
}
