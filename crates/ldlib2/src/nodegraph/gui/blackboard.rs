//! `gui/blackboard/` — the panel with the variables of a graph, and the groups they are in.
//!
//! What a variable is and what may be done with one is the model's:
//! [`variable`](crate::nodegraph::variable) and the [`GraphModel`] around it. The panel is a
//! [`TreeList`] of what that has. Of the 40 KB a good part is that tree a second time, a map from its
//! items to elements, a change set to look through for whether to build it again, and code to put back
//! what was unfolded. The list keeps the row of whatever is still there by itself, so all it is given
//! is [`BoardNode`]: a uid, and where to look up the rest.
//!
//! # Where the classes went
//!
//! | Java | Here |
//! |---|---|
//! | `Blackboard` | [`Blackboard`], and the rules in [`move_command`] and [`variable_command`] |
//! | `GroupItemTreeNode` | [`BoardNode`] |
//! | `BlackboardGroup` | a row with a folder in it |
//! | `BlackboardVariableProperty` | [`VariableRow`]. Its two editors are rows of an [`ElementInspector`] |
//! | `BlackboardElement` | `name_field` of [`inline`](super::inline), which every name is typed into |
//!
//! Dropping a variable on the canvas is [`GraphView::drop_variable`], for it is the canvas that knows
//! what is there.
//!
//! # Deviations
//!
//! - A type has no icon in the model. A variable has a swatch in the colour its wires have.
//! - Where a group is in is compared by the whole way down, so that a row that goes somewhere else is
//!   made anew, with the indent it has there.
//! - The menu of a graph that is read only is empty. In Java it is there, and does nothing.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use glam::Vec2;
use serde_json::Value;
use taffy::{AlignItems, Display, FlexDirection};
use uuid::Uuid;

use super::canvas::GraphView;
use super::command::Command;
use super::inline::name_field;
use super::inspect::{ElementInspector, name_of, patient_editor};
use super::link::CanvasLink;
use super::node::ValuePlace;
use crate::configurator::core::{Configurator, ConfiguratorKind};
use crate::gui::texture::Icons;
use crate::gui::ui::elements::menu::Menu;
use crate::gui::ui::elements::scroll::ScrollerView;
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::tree_list::{DraggedNodes, DropMode, TreeList, TreeOptions};
use crate::gui::ui::elements::{Bindable, Toolkit};
use crate::gui::ui::style::engine::StyleOrigin;
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::util::{ITreeNode, MenuBuilder, MenuNode};
use crate::gui::ui::widget::{Drag, EventKind, Plain, UIElement, UIEvent, WeakUIElement, Widget};
use crate::nodegraph::element::Capabilities;
use crate::nodegraph::graph::GraphModel;
use crate::nodegraph::variable::VariableCreationInfos;

const FULL: Length = Length::Percent(100.0);
/// How high a row is, and the line with an editor in it.
const ROW: f32 = 10.0;
const EDITOR_ROW: f32 = 14.0;
const ICON: f32 = 9.0;
/// What a new one is called.
const NEW_VARIABLE: &str = "New Variable";
const NEW_GROUP: &str = "New Group";
/// The class of the label a name is in.
const NAME_CLASS: &str = "__blackboard_name__";
const ICON_CLASS: &str = "__blackboard_icon__";

// ---- the rules ----

/// `performGroupItemDrop` — what it means to drop a variable or a group on another, or between two.
/// `None` where that is not allowed, or changes nothing.
///
/// - Into something is only for a group, and is at its end.
/// - Before and after are in the group the other one is in.
/// - A group goes nowhere into itself.
pub fn move_command(
    graph: &GraphModel,
    item: Uuid,
    target: Uuid,
    mode: DropMode,
) -> Option<Command> {
    let group = match mode {
        DropMode::Into => target,
        DropMode::Before | DropMode::After => graph.parent_group(target)?,
    };
    let items = &graph.group(group)?.items;
    if item == target || group == item || graph.is_in_group(group, item) {
        return None;
    }
    let from = items.iter().position(|other| *other == item);
    let index = match mode {
        DropMode::Into => None,
        _ => {
            let at = items.iter().position(|other| *other == target)?;
            let before = at + usize::from(mode == DropMode::After);
            // It is taken out first, and what was below it moves up.
            let index = before - usize::from(from.is_some_and(|from| from < before));
            Some(index).filter(|index| Some(*index) != from)?.into()
        }
    };
    Some(Command::MoveGroupItem { item, group, index })
}

/// `getTargetGroupForNewVariable` — the group that is selected, or `None` for the section.
fn selected_group(view: &GraphView, graph: &GraphModel) -> Option<Uuid> {
    let mut selected = view.selection().iter().copied();
    selected.find(|uid| graph.group(*uid).is_some_and(|group| !group.is_section))
}

/// `createVariable` — another variable like the last one, in the group that is selected. When the graph
/// does not have variables of its type, it is of the first one it has.
pub fn variable_command(
    view: &GraphView,
    graph: &GraphModel,
    last: &VariableCreationInfos,
) -> Command {
    let types = graph.variable_support_types();
    let is_known = types.is_empty() || types.contains(&last.data_type);
    let other = types.first().filter(|_| !is_known);
    Command::CreateVariable(VariableCreationInfos {
        name: NEW_VARIABLE.to_owned(),
        data_type: other.unwrap_or(&last.data_type).clone(),
        group: selected_group(view, graph),
        index_in_group: None,
        uid: None,
        ..last.clone()
    })
}

/// `createGroup` — in the group that is selected.
pub fn group_command(view: &GraphView, graph: &GraphModel) -> Command {
    Command::CreateGroup {
        name: NEW_GROUP.to_owned(),
        parent: selected_group(view, graph),
        index: None,
    }
}

// ---- the tree ----

/// What the panel knows of a variable or a group.
#[derive(Clone, Debug, PartialEq)]
struct BoardItem {
    name: String,
    /// `getItems`, of a group.
    items: Option<Vec<Uuid>>,
    /// Of the type of a variable.
    color: i32,
}

/// The variables and groups as they were when somebody last looked.
#[derive(Default)]
struct Board(RefCell<HashMap<Uuid, BoardItem>>);

impl Board {
    /// `updateFromModel`. Returns the section, of which there is one.
    fn update(&self, view: &GraphView, graph: &GraphModel) -> Option<Uuid> {
        let mut found = HashMap::new();
        let section = graph.sections().find(|section| section.name.is_empty());
        let section = section.or_else(|| graph.sections().next())?.uid;
        let mut open = vec![section];
        while let Some(uid) = open.pop() {
            let item = if let Some(group) = graph.group(uid) {
                open.extend(&group.items);
                BoardItem {
                    name: group.name.clone(),
                    items: Some(group.items.clone()),
                    color: 0,
                }
            } else if let Some(variable) = graph.variable(uid) {
                BoardItem {
                    name: variable.name.clone(),
                    items: None,
                    color: view.type_color(&variable.data_type),
                }
            } else {
                // One that is missing. There is nothing to say about it.
                continue;
            };
            found.insert(uid, item);
        }
        self.0.replace(found);
        Some(section)
    }
}

/// `GroupItemTreeNode` — a variable or a group in the tree.
#[derive(Clone)]
pub struct BoardNode {
    board: Rc<Board>,
    uid: Uuid,
    parent: Option<Rc<BoardNode>>,
}

impl PartialEq for BoardNode {
    fn eq(&self, other: &Self) -> bool {
        self.uid == other.uid && self.parent == other.parent
    }
}

impl ITreeNode for BoardNode {
    type Key = Uuid;
    type Content = ();

    fn key(&self) -> &Uuid {
        &self.uid
    }

    fn parent(&self) -> Option<Self> {
        self.parent.as_deref().cloned()
    }

    fn children(&self) -> Vec<Self> {
        let items = self.board.0.borrow();
        let own = items.get(&self.uid).and_then(|item| item.items.as_ref());
        let own = own.into_iter().flatten();
        let parent = Rc::new(self.clone());
        let child = |uid: &Uuid| Self {
            board: Rc::clone(&self.board),
            uid: *uid,
            parent: Some(Rc::clone(&parent)),
        };
        own.filter(|uid| items.contains_key(uid))
            .map(child)
            .collect()
    }
}

// ---- the panel ----

/// `Blackboard`. Made for one canvas, and shows whatever graph that has.
pub struct Blackboard {
    kit: Toolkit,
    link: CanvasLink,
    own: RefCell<WeakUIElement>,
    board: Rc<Board>,
    /// `treeList`, a [`TreeList`] of [`BoardNode`]s.
    pub tree: UIElement,
    /// `scrollerView`, a [`ScrollerView`].
    pub scroller: UIElement,
    /// `lastVariableInfos` — what the next variable is like.
    last: RefCell<VariableCreationInfos>,
    /// Where the right button went down.
    pressed: Cell<Option<Vec2>>,
}

type Tree = TreeList<BoardNode>;

impl Blackboard {
    /// `new Blackboard(graphView)`. `None` when `canvas` is no canvas.
    pub fn new(kit: &Toolkit, canvas: &UIElement) -> Option<Self> {
        let link = CanvasLink::new(canvas)?;
        let board: Rc<Board> = Rc::default();
        let (tools, to) = (kit.clone(), link.clone());
        let tree = kit.element(Tree::new(kit, move |node| make_row(&tools, &to, node)));
        let scroller = kit.element(ScrollerView::new(kit));
        scroller.add_class("__blackboard_scroller__");
        scroller.layout().width(FULL).height(FULL);
        Some(Self {
            kit: kit.clone(),
            link,
            own: RefCell::default(),
            board,
            tree,
            scroller,
            last: RefCell::default(),
            pressed: Cell::new(None),
        })
    }

    /// `setLastVariableInfos`.
    pub fn set_last_variable(&self, infos: VariableCreationInfos) -> &Self {
        self.last.replace(infos);
        self
    }

    fn list(&self) -> Option<&Tree> {
        self.tree.widget()
    }

    /// `updateModelChanges` and `onSelectionChanged` — follows the graph, and what is selected in it.
    pub fn follow(&self) {
        let board = Rc::clone(&self.board);
        let now = self.link.with(|view, graph| {
            let section = board.update(view, graph);
            (section, view.selection().to_vec())
        });
        let (Some((section, selection)), Some(list)) = (now, self.list()) else {
            return;
        };
        let root = list.root().map(|root| root.uid);
        if root != section {
            list.set_root(section.map(|uid| BoardNode {
                board: Rc::clone(&self.board),
                uid,
                parent: None,
            }));
        }
        let rows = list.rows();
        for (node, row) in &rows {
            self.name_row(node, row);
        }
        let selected = rows.into_iter().map(|(node, _)| node);
        list.set_selected(selected.filter(|node| selection.contains(&node.uid)), false);
    }

    /// `label.setText(getModel().getName())`, and the colour of its type.
    fn name_row(&self, node: &BoardNode, row: &UIElement) {
        let items = self.board.0.borrow();
        let part = |class: &str| row.select(&format!(".{class}")).into_iter().next();
        let (Some(item), Some(label)) = (items.get(&node.uid), part(NAME_CLASS)) else {
            return;
        };
        if let Some(label) = label.widget::<TextElement>() {
            label.set_value(Text::literal(&item.name), true);
        }
        // A type of another colour, which may also be told to the canvas later.
        let look = Texture::fill(item.color);
        let icon = part(ICON_CLASS).filter(|_| item.items.is_none());
        if let Some(icon) = icon.filter(|icon| icon.style().background() != look) {
            icon.style().set_background(look);
        }
    }

    /// `createMenu` — another variable, another group, and deleting what is selected.
    pub fn menu(&self) -> MenuNode {
        let mut menu = MenuBuilder::default();
        let state = self.link.with(|view, graph| {
            let is_item = |uid: &Uuid| {
                graph.variable(*uid).is_some() || graph.group(*uid).is_some_and(|g| !g.is_section)
            };
            (view.read_only, view.selection().iter().any(is_item))
        });
        let Some((false, has_selected)) = state else {
            return menu.build();
        };
        let own = self.own.borrow().clone();
        let run = move |action: fn(&Self)| {
            let own = own.clone();
            move || {
                let own = own.upgrade();
                if let Some(own) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    action(own);
                }
            }
        };
        menu.leaf("graph.commands.create_variable", run(Self::create_variable));
        menu.leaf("graph.commands.create_group", run(Self::create_group));
        if has_selected {
            let delete = |own: &Self| {
                own.link.attempt(|view, graph| view.delete_selection(graph));
            };
            menu.leaf("graph.commands.delete", run(delete));
        }
        menu.build()
    }

    /// See [`variable_command`].
    pub fn create_variable(&self) {
        let last = self.last.borrow().clone();
        let command = self
            .link
            .with(|view, graph| variable_command(view, graph, &last));
        if let Some(command) = command {
            self.link.dispatch(command);
        }
        self.follow();
    }

    /// See [`group_command`].
    pub fn create_group(&self) {
        let command = self.link.with(|view, graph| group_command(view, graph));
        if let Some(command) = command {
            self.link.dispatch(command);
        }
        self.follow();
    }

    /// `onBlackboardMouseUp` — a right click that was no drag.
    fn on_mouse_up(&self, event: &mut UIEvent) {
        let pressed = self.pressed.take().filter(|_| event.button == 1);
        let is_click = pressed.is_some_and(|at| at.distance_squared(event.position) < 1.0);
        if let Some(ui) = event.current.ui().filter(|_| is_click) {
            Menu::open(&self.kit, &ui, &self.menu(), event.position);
        }
    }

    /// `onDragVariablesIntoGraph` — a row was let go somewhere, and that was the canvas.
    fn on_drag_end(&self, event: &mut UIEvent) {
        let dragged = event.drag.as_ref();
        let dragged = dragged.and_then(Drag::object::<DraggedNodes<BoardNode>>);
        let Some(DraggedNodes(nodes)) = dragged else {
            return;
        };
        let canvas = self.link.canvas();
        let is_over = |canvas: &UIElement| {
            let over = event.related.as_ref();
            over.is_some_and(|over| canvas == over || canvas.is_ancestor_of(over))
        };
        let Some(canvas) = canvas.filter(is_over) else {
            return;
        };
        let at = canvas.to_local(event.position);
        for node in nodes {
            self.link
                .attempt(|view, graph| match graph.variable(node.uid) {
                    Some(_) => view.drop_variable(graph, node.uid, at),
                    None => Ok(()),
                });
        }
    }
}

impl Widget for Blackboard {
    fn element_name(&self) -> &str {
        "graph-blackboard"
    }

    fn init(&self, element: &UIElement) {
        self.own.replace(element.downgrade());
        element.add_class("__blackboard__");
        element.layout().width(FULL).height(FULL);
        element.add_child(&self.scroller);
        if let Some(view) = self.scroller.widget::<ScrollerView>() {
            view.port.style().set_background(Texture::default());
            view.port.layout().padding_all(0.0);
            view.container.add_child(&self.tree);
        }
        self.tree.mark_as_internal();
        if let Some(list) = self.list() {
            list.set_options(TreeOptions {
                hides_root: true,
                double_click_expands: false,
                ..TreeOptions::default()
            });
            let link = self.link.clone();
            list.on_select(move |nodes| {
                // None are when a row is gone, and then that is nobody's choice.
                if !nodes.is_empty() {
                    let uids: Vec<_> = nodes.iter().map(|node| node.uid).collect();
                    link.with(|view, graph| view.select(graph, uids));
                }
            });
            let (asked, told) = (self.link.clone(), self.link.clone());
            let command = |link: &CanvasLink, item: &[BoardNode], target: &BoardNode, mode| {
                let item = item.first()?.uid;
                let command = |view: &mut GraphView, graph: &mut GraphModel| {
                    let command = move_command(graph, item, target.uid, mode);
                    command.filter(|_| !view.read_only)
                };
                link.with(command).flatten()
            };
            list.set_reorder(
                move |drop| command(&asked, &drop.dragged, &drop.target, drop.mode).is_some(),
                move |drop| {
                    if let Some(command) = command(&told, &drop.dragged, &drop.target, drop.mode) {
                        told.dispatch(command);
                    }
                },
            );
        }
        let on = |kind: EventKind, is_capture: bool, run: fn(&Self, &mut UIEvent)| {
            let listener = move |event: &mut UIEvent| {
                let own = event.current.clone();
                if let Some(own) = own.widget::<Self>() {
                    run(own, event);
                }
            };
            if is_capture {
                element.on_capture(kind, listener);
            } else {
                element.on(kind, listener);
            }
        };
        on(EventKind::Tick, false, |own, _| own.follow());
        on(EventKind::MouseDown, false, |own, event| {
            let at = (event.button == 1).then_some(event.position);
            own.pressed.set(at);
        });
        on(EventKind::MouseUp, false, Self::on_mouse_up);
        on(EventKind::DragEnd, true, Self::on_drag_end);
        self.follow();
    }
}

// ---- rows ----

/// `onItemUICreate`.
fn make_row(kit: &Toolkit, link: &CanvasLink, node: &BoardNode) -> UIElement {
    let item = node.board.0.borrow().get(&node.uid).cloned();
    let Some(item) = item else {
        return kit.element(Plain);
    };
    if item.items.is_some() {
        let icon = Icons::get("folder").unwrap_or_default();
        let row = title_row(kit, link, node.uid, &item.name, icon);
        row.add_class("__blackboard-group__");
        return row;
    }
    let title = title_row(kit, link, node.uid, &item.name, Texture::fill(item.color));
    kit.element(VariableRow::new(kit, link, node.uid, title))
}

/// A picture and a name, which a double click on it lets the user change.
fn title_row(kit: &Toolkit, link: &CanvasLink, uid: Uuid, name: &str, icon: Texture) -> UIElement {
    let row = kit.element(Plain);
    let layout = row.layout();
    layout.flex_direction(FlexDirection::Row).gap_all(2.0);
    layout.align_items(Some(AlignItems::Center));
    layout.flex(Some(1.0)).min_height(ROW);
    let picture = kit.element(Plain);
    picture.add_class(ICON_CLASS);
    picture.layout().width(ICON).height(ICON).flex_shrink(0.0);
    picture.style().set_background(icon);
    row.add_child(&picture);
    let label = kit.element(TextElement::label(kit));
    label.add_class(NAME_CLASS);
    label.layout().height(ICON).flex(Some(1.0));
    label.style().set_overflow_visible(false);
    if let Some(widget) = label.widget::<TextElement>() {
        widget.set_text(Text::literal(name));
    }
    let (kit, link) = (kit.clone(), link.clone());
    label.on(EventKind::DoubleClick, move |event| {
        if event.button == 0 && rename_in(&kit, &link, uid, &event.current) {
            event.stop_propagation();
        }
    });
    row.add_child(&label);
    row
}

/// `BlackboardElement.startInlineRename` — a field in the place of a label. False where nothing may be
/// renamed.
fn rename_in(kit: &Toolkit, link: &CanvasLink, uid: Uuid, label: &UIElement) -> bool {
    let name = link.with(|view, graph| {
        let can = graph.capabilities(uid).has(Capabilities::RENAMABLE) && !view.read_only;
        can.then(|| name_of(graph, uid)).flatten()
    });
    let place = label.parent().zip(label.sibling_index());
    let (Some(name), Some((row, index))) = (name.flatten(), place) else {
        return false;
    };
    let (target, shown) = (link.clone(), label.downgrade());
    let field = name_field(
        kit,
        &name,
        move |name| {
            target.dispatch(Command::Rename { element: uid, name });
        },
        move |field| {
            field.remove_self();
            if let Some(label) = shown.upgrade() {
                label.layout().at(StyleOrigin::Important).unset(P::DISPLAY);
            }
        },
    );
    field.layout().height(ROW).flex(Some(1.0));
    if !row.add_child_at(&field, index) {
        return false;
    }
    label
        .layout()
        .at(StyleOrigin::Important)
        .display(Display::None);
    field.focus();
    true
}

/// `BlackboardVariableProperty` — a variable, and folded away under it, its type and the value it
/// starts with.
pub struct VariableRow {
    kit: Toolkit,
    inspector: ElementInspector,
    title: UIElement,
    /// `collapseToggle`.
    pub arrow: UIElement,
    /// `contentContainer`.
    pub content: UIElement,
    is_open: Cell<bool>,
    /// What the editors were made for.
    shown: RefCell<Value>,
}

impl VariableRow {
    fn new(kit: &Toolkit, link: &CanvasLink, variable: Uuid, title: UIElement) -> Self {
        let arrow = kit.element(Plain);
        arrow.add_class("__blackboard-var-prop_collapse-toggle__");
        arrow.layout().width(ICON).height(ICON).flex_shrink(0.0);
        let content = kit.element(Plain);
        content.add_class("__blackboard-var-prop_content__");
        content.layout().padding_all(3.0).gap_all(2.0);
        Self {
            kit: kit.clone(),
            inspector: ElementInspector {
                link: link.clone(),
                element: variable,
            },
            title,
            arrow,
            content,
            is_open: Cell::new(false),
            shown: RefCell::default(),
        }
    }

    /// `isCollapsed`, the other way around.
    pub fn is_open(&self) -> bool {
        self.is_open.get()
    }

    /// `setCollapsed`.
    pub fn set_open(&self, is_open: bool) {
        self.is_open.set(is_open);
        let (arrow, display) = if is_open {
            ("down_arrow_no_bar_s_white", Display::Flex)
        } else {
            ("right_arrow_no_bar_s_white", Display::None)
        };
        let icon = Icons::get(arrow).unwrap_or_default();
        self.arrow.style().set_background(icon);
        let layout = self.content.layout().at(StyleOrigin::Important);
        layout.display(display);
        self.refill();
    }

    /// `updateUIFromModel` — the editors for the type and the value there are now. Not while one is in
    /// use.
    fn refill(&self) {
        if !self.is_open() || self.content.is_self_or_child_focused() {
            return;
        }
        let place = ValuePlace::Variable(self.inspector.element);
        let value = ElementInspector::value_row(&self.inspector.link, &place);
        let rows: Vec<_> = [Some(self.inspector.type_row()), value]
            .into_iter()
            .flatten()
            .collect();
        let state = rows.iter().filter_map(Configurator::as_value);
        let state: Value = state.map(|row| row.value()).collect::<Vec<_>>().into();
        // Null is what there is before the first time, and never a list.
        if *self.shown.borrow() == state {
            return;
        }
        self.shown.replace(state);
        self.content.clear_children();
        for row in &rows {
            if let ConfiguratorKind::Value(value) = &row.kind {
                let line = self.kit.element(Plain);
                let layout = line.layout();
                layout.flex_direction(FlexDirection::Row).gap_all(2.0);
                layout.align_items(Some(AlignItems::Center));
                layout.min_height(EDITOR_ROW);
                let label = self.kit.text_row(row.name.as_str());
                label.layout().flex(Some(1.0));
                let target = value.clone();
                let edit = Rc::new(move |value| target.edit(value).is_some());
                let editor = patient_editor(&self.kit, value, edit);
                editor.layout().flex(Some(2.0));
                line.add_child(&label);
                line.add_child(&editor);
                self.content.add_child(&line);
            }
        }
    }
}

impl Widget for VariableRow {
    fn element_name(&self) -> &str {
        "graph-variable"
    }

    fn init(&self, element: &UIElement) {
        element.add_class("__blackboard-var-prop__");
        element.layout().flex(Some(1.0)).margin_all(2.0);
        self.title.layout().padding_all(4.0);
        let look = "sprite(ldlib2:textures/gui/gdp_styles.png, 29, 15, 13, 13, 4, 4, 4, 4)";
        self.title
            .style()
            .set_background(Texture::parse(look).unwrap_or_default());
        self.title.add_child(&self.arrow);
        element.add_child(&self.title);
        element.add_child(&self.content);
        let own = element.downgrade();
        self.arrow.on(EventKind::MouseDown, move |event| {
            let own = own.upgrade();
            let row = own.as_ref().and_then(UIElement::widget::<Self>);
            if let Some(row) = row.filter(|_| event.button == 0) {
                row.set_open(!row.is_open());
                event.stop_propagation();
            }
        });
        element.on(EventKind::Tick, |event| {
            let own = event.current.clone();
            if let Some(row) = own.widget::<Self>() {
                row.refill();
            }
        });
        self.set_open(false);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use serde_json::json;

    use super::super::fixture::{Desk, graph, middle, node, plain_view};
    use super::*;
    use crate::gui::ui::elements::edit::keys;
    use crate::nodegraph::{ModifierFlags, TypeHandle, VariableKind};

    fn variable(graph: &mut GraphModel, name: &str) -> Uuid {
        let infos = VariableCreationInfos::new(name, TypeHandle::FLOAT, VariableKind::Local);
        graph.create_variable(infos).unwrap()
    }

    /// A panel of 300 by 400 beside the canvas.
    fn board(graph: GraphModel) -> (Desk, UIElement) {
        let desk = Desk::new(graph);
        let board = Blackboard::new(&desk.kit, &desk.canvas).unwrap();
        let board = desk.kit.element(board);
        let holder = desk.kit.element(Plain);
        holder.layout().width(300.0).height(400.0);
        holder
            .layout()
            .position_type(taffy::Position::Absolute)
            .left(600.0)
            .top(0.0);
        holder.add_child(&board);
        desk.root.add_child(&holder);
        desk.tick();
        (desk, board)
    }

    fn own(board: &UIElement) -> &Blackboard {
        board.widget().unwrap()
    }

    fn rows(board: &UIElement) -> Vec<(BoardNode, UIElement)> {
        own(board).list().unwrap().rows()
    }

    fn row(board: &UIElement, uid: Uuid) -> UIElement {
        rows(board)
            .into_iter()
            .find(|(node, _)| node.uid == uid)
            .unwrap()
            .1
    }

    /// Where the name of a row is.
    fn label(board: &UIElement, uid: Uuid) -> UIElement {
        row(board, uid).select(&format!(".{NAME_CLASS}")).remove(0)
    }

    fn names(board: &UIElement) -> Vec<String> {
        let name = |(_, row): (BoardNode, UIElement)| {
            let label = row.select(&format!(".{NAME_CLASS}")).remove(0);
            let text = label.widget::<TextElement>().unwrap().value();
            text.0[0].content.clone()
        };
        rows(board).into_iter().map(name).collect()
    }

    #[test]
    fn an_empty_blackboard_offers_something_to_put_there() {
        let (desk, board) = board(graph());
        assert!(rows(&board).is_empty());
        let menu = own(&board).menu();
        assert_eq!(menu.children().len(), 2, "there is nothing to delete");
        own(&board).create_variable();
        own(&board).create_variable();
        own(&board).create_group();
        desk.tick();
        assert_eq!(
            names(&board),
            ["New Variable", "New Variable.0", "New Group"]
        );
        desk.with(|view, _| view.read_only = true);
        assert!(own(&board).menu().is_leaf());
        own(&board).create_group();
        assert_eq!(rows(&board).len(), 3);
        assert!(
            Blackboard::new(&desk.kit, &board).is_none(),
            "that is no canvas"
        );
    }

    #[test]
    fn a_new_one_goes_into_the_group_that_is_selected_and_is_like_the_last() {
        let mut graph = graph();
        let group = graph.create_group("Group", &[]);
        let mut view = plain_view(&graph);
        view.select(&graph, [group]);
        let last = VariableCreationInfos {
            data_type: TypeHandle::LONG,
            modifiers: ModifierFlags::Read,
            ..VariableCreationInfos::default()
        };
        let Command::CreateVariable(infos) = variable_command(&view, &graph, &last) else {
            panic!("another command");
        };
        assert_eq!(
            (infos.group, infos.modifiers),
            (Some(group), ModifierFlags::Read)
        );
        assert_eq!(
            Some(&infos.data_type),
            graph.variable_support_types().first(),
            "it has no long"
        );
        let section = graph.sections().next().unwrap().uid;
        view.select(&graph, [section]);
        assert!(matches!(
            group_command(&view, &graph),
            Command::CreateGroup { parent: None, .. }
        ));
    }

    #[test]
    fn dropping_an_item_puts_it_before_into_or_after() {
        let mut graph = graph();
        let [a, b, c] = ["a", "b", "c"].map(|name| variable(&mut graph, name));
        let (outer, inner) = (
            graph.create_group("outer", &[]),
            graph.create_group("inner", &[]),
        );
        let section = graph.sections().next().unwrap().uid;
        let place =
            |graph: &GraphModel, item, target, mode| match move_command(graph, item, target, mode)?
            {
                Command::MoveGroupItem { group, index, .. } => Some((group, index)),
                other => panic!("{other:?}"),
            };
        use DropMode::{After, Before, Into};
        assert_eq!(
            place(&graph, a, c, Before),
            Some((section, Some(1))),
            "it was above"
        );
        assert_eq!(place(&graph, a, c, After), Some((section, Some(2))));
        assert_eq!(place(&graph, c, a, Before), Some((section, Some(0))));
        assert_eq!(place(&graph, a, b, Before), None, "there it is");
        assert_eq!(place(&graph, a, a, After), None);
        assert_eq!(place(&graph, a, b, Into), None, "that is no group");
        assert_eq!(place(&graph, a, outer, Into), Some((outer, None)));
        assert!(graph.insert_item(outer, inner, None) && graph.insert_item(inner, b, None));
        assert_eq!(place(&graph, outer, inner, Into), None, "into itself");
        assert_eq!(
            place(&graph, outer, b, After),
            None,
            "nor beside something in it"
        );
        assert_eq!(place(&graph, a, b, After), Some((inner, Some(1))));
    }

    #[test]
    fn the_panel_and_the_canvas_have_one_selection() {
        let mut graph = graph();
        let [a, b] = ["a", "b"].map(|name| variable(&mut graph, name));
        let add = node(&mut graph, "Add", 0.0, 0.0);
        let (desk, board) = board(graph);
        desk.click(middle(&label(&board, a)));
        assert_eq!(desk.with(|view, _| view.selection().to_vec()), [a]);
        desk.with(|view, graph| view.select(graph, [b]));
        desk.tick();
        let selected = || {
            let selected = own(&board).list().unwrap().selected().into_iter();
            selected.map(|node| node.uid).collect::<Vec<_>>()
        };
        assert_eq!(selected(), [b]);
        assert_eq!(own(&board).menu().children().len(), 3, "and now there is");
        desk.with(|view, graph| view.delete_selection(graph))
            .unwrap();
        desk.tick();
        assert_eq!(names(&board), ["a"]);
        desk.click(Vec2::new(20.0, 5.0));
        assert_eq!(desk.with(|view, _| view.selection().to_vec()), [add]);
        assert!(selected().is_empty());
    }

    #[test]
    fn a_variable_is_dragged_among_the_others_and_onto_the_canvas() {
        let mut graph = graph();
        let [a, b] = ["a", "b"].map(|name| variable(&mut graph, name));
        let add = node(&mut graph, "Add", 0.0, 0.0);
        let (desk, board) = board(graph);
        let bottom = row(&board, b);
        let below = bottom.position() + bottom.size() - Vec2::new(150.0, 2.0);
        desk.drag(middle(&label(&board, a)), below);
        assert_eq!(names(&board), ["b", "a"]);

        // Over the first input, which takes a number.
        desk.drag(middle(&label(&board, a)), Vec2::new(8.5, 26.0));
        desk.with(|_, graph| {
            let made = graph.nodes().last().unwrap();
            assert_eq!(made.kind.declaration(), Some(a));
            let port = super::super::fixture::input(add, "a");
            assert_eq!(graph.connected_ports(&port)[0].node, made.uid);
        });
        assert_eq!(names(&board), ["b", "a"], "it is still here");
    }

    #[test]
    fn a_name_is_changed_in_its_row() {
        let mut graph = graph();
        let a = variable(&mut graph, "a");
        let (desk, board) = board(graph);
        let name = label(&board, a);
        let at = middle(&name);
        desk.click(at);
        desk.click(at);
        assert!(!name.is_displayed());
        desk.write("bc");
        desk.key(keys::ENTER);
        assert!(name.is_displayed());
        assert_eq!(names(&board), ["abc"]);
        assert_eq!(
            desk.with(|_, graph| graph.variable(a).unwrap().name.clone()),
            "abc"
        );
    }

    #[test]
    fn a_variable_unfolds_to_its_type_and_value() {
        let mut graph = graph();
        let a = variable(&mut graph, "a");
        let (desk, board) = board(graph);
        let element = row(&board, a).children().remove(1);
        let own = element.widget::<VariableRow>().unwrap();
        assert!(!own.is_open() && !own.content.is_displayed());
        desk.click(middle(&own.arrow));
        assert!(own.is_open() && own.content.is_displayed());
        assert_eq!(own.content.children().len(), 2);
        let first = own.content.children().remove(0);
        // Another type has another editor, and the same one stays while nothing changed.
        desk.tick();
        assert_eq!(own.content.children()[0], first);
        desk.with(|_, graph| {
            graph.edit_variable(a, |variable| variable.data_type = TypeHandle::STRING);
        });
        desk.tick();
        assert_ne!(own.content.children()[0], first);
        let swatch = element.select(&format!(".{ICON_CLASS}")).remove(0);
        let color = desk.with(|view, _| view.type_color(&TypeHandle::STRING));
        assert_eq!(swatch.style().background(), Texture::fill(color));
        assert_eq!(*own.shown.borrow(), json!(["String", ""]));
    }

    #[test]
    fn a_panel_that_is_gone_is_held_by_nothing() {
        let mut graph = graph();
        let a = variable(&mut graph, "a");
        let (desk, board) = board(graph);
        let element = row(&board, a).children().remove(1);
        element.widget::<VariableRow>().unwrap().set_open(true);
        drop(element);
        let parts: Vec<_> = board.flatten().iter().map(UIElement::downgrade).collect();
        assert!(parts.len() > 10);
        board.parent().unwrap().remove_self();
        drop(board);
        desk.tick();
        assert!(parts.iter().all(|part| part.upgrade().is_none()));
    }

    #[test]
    fn a_right_click_opens_the_menu() {
        let (desk, board) = board(graph());
        let at = Vec2::new(700.0, 200.0);
        let menus = || {
            desk.root
                .children()
                .iter()
                .filter(|child| child.widget::<Menu>().is_some())
                .count()
        };
        let click = |to: Vec2| {
            desk.ui.mouse_moved(at);
            desk.ui.mouse_pressed(at, 1);
            desk.ui.mouse_moved(to);
            desk.ui.mouse_released(to, 1, Instant::now());
            desk.tick();
        };
        click(at + Vec2::splat(20.0));
        assert_eq!(menus(), 0, "it was moved");
        click(at);
        assert_eq!(menus(), 1);
        assert!(board.parent().is_some());
    }
}
