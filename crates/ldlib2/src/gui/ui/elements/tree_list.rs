//! `TreeList` — a tree, one row under the other, whose branches fold.
//!
//! It is over any [`ITreeNode`], and [`FileNode`](super::super::util::FileNode) is one: a list of files is
//! this over that, which reads them through [`AssetFiles`](crate::utils::assets::AssetFiles). A file that
//! says `<tree-list/>` cannot name a type, so what it gets is a tree of [`Value`]s, [`ValueNode`].
//!
//! # One list instead of four maps
//!
//! Java keeps which nodes have a row, which children each row showed, which nodes are unfolded and which
//! element belongs to which, and every change edits all four. Here there are the rows, in order, each with
//! its node and whether it is unfolded. Folding, unfolding and a tree that changed by itself are the same
//! thing done to them: walk the tree as it is now, keep the row of every node that still has one, and make
//! or take away the others.
//!
//! The walk is made anew in every tick, unless the tree is said not to change. Only what is unfolded can
//! have gained or lost children, so it costs what the list shows and not what the tree holds.
//!
//! # What was dropped
//!
//! - `setDragPayloadFactory`, which nothing calls. What is dragged says what it is: [`DraggedNodes`].
//! - `isMouseOverNodeAbove` and its two siblings, which are [`DropMode`] worked out a second time.
//!
//! # Deviations
//!
//! - A row stays the same element while its node is there. Java makes the rows under a node again when any
//!   of its children changed, and what was hovered or typed into in one is gone.
//! - Only a node with a row can be unfolded. Java remembers it for others, until they show up.
//! - A click with shift selects the row that was clicked, too, and only does so between siblings. In Java
//!   the last one is left out.
//! - Rows are parts of the list. In Java they are saved with it, and are there twice after loading.
//! - Dragging starts when the pointer leaves the row, and not when it goes from the arrow to the text.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use glam::Vec2;
use serde_json::Value;
use taffy::{AlignItems, FlexDirection};

use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::{Length, Texture};
use super::super::util::{ITreeNode, TreeNode};
use super::super::widget::{Drag, EventKind, StyleGroup, UIElement, UIEvent, Widget};
use super::keywords::{TextWrap, Vertical};
use super::skin::{self, texture};
use super::text::{Text, TextElement};
use super::text_field::Area;
use super::{Own, Plain, ReadStyle, Toolkit, method, watch};

const FULL: Length = Length::Percent(100.0);
/// How much further in each level is.
const INDENT: f32 = 5.0;

/// The tree of a `<tree-list/>`: whatever values someone puts into it.
pub type ValueNode = TreeNode<Value, Value>;

type Maker<N> = Rc<dyn Fn(&N) -> UIElement>;
type Check<N> = Rc<dyn Fn(&N) -> bool>;
type Hook<N> = Rc<dyn Fn(&N)>;
type RowHook<N> = Rc<dyn Fn(&N, &UIElement)>;
type SelectHook<N> = Rc<dyn Fn(&[N])>;
type ReorderCheck<N> = Rc<dyn Fn(&Reorder<N>) -> bool>;
type ReorderHook<N> = Rc<dyn Fn(&Reorder<N>)>;

/// The setters of `TreeList` that take a boolean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeOptions {
    /// `flattenRoot` — the root has no row, and its children are the top level.
    pub hides_root: bool,
    /// `staticTree` — the tree does not change by itself, and need not be looked at in every tick.
    pub is_static: bool,
    /// `supportMultipleSelection`, with ctrl and shift.
    pub is_multiple: bool,
    /// `doubleClickToExpand`.
    pub double_click_expands: bool,
    /// `rightClickToExpand`.
    pub right_click_expands: bool,
    /// `widthFitsContent` — the list is as wide as its widest row, and at least as wide as what it is in.
    /// For one in a view that scrolls sideways. The rows have to say how wide they are.
    pub fits_content: bool,
}

impl Default for TreeOptions {
    fn default() -> Self {
        Self {
            hides_root: false,
            is_static: false,
            is_multiple: false,
            double_click_expands: true,
            right_click_expands: false,
            fits_content: false,
        }
    }
}

/// `DropMode` — where something is dropped, seen from the row it is dropped on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropMode {
    /// `BEFORE`.
    Before,
    /// `INTO`.
    Into,
    /// `AFTER`.
    After,
}

/// `ReorderRequest` — nodes that were dragged somewhere else. Moving them is for whoever has the tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Reorder<N> {
    /// `dragged`.
    pub dragged: Vec<N>,
    /// `target`.
    pub target: N,
    /// `mode`.
    pub mode: DropMode,
}

/// What is dragged while rows are, for something outside of the list to recognise.
pub struct DraggedNodes<N>(pub Vec<N>);

/// `reorderValidator` and `onReorder`.
struct Reordering<N> {
    is_allowed: ReorderCheck<N>,
    run: ReorderHook<N>,
}

/// A node that is shown.
struct Row<N> {
    node: N,
    element: UIElement,
    arrow: UIElement,
    is_expanded: bool,
}

impl<N: Clone> Clone for Row<N> {
    fn clone(&self) -> Self {
        Self {
            node: self.node.clone(),
            element: self.element.clone(),
            arrow: self.arrow.clone(),
            is_expanded: self.is_expanded,
        }
    }
}

/// `TreeList`.
pub struct TreeList<N> {
    kit: Toolkit,
    own: Own,
    options: Cell<TreeOptions>,
    root: RefCell<Option<N>>,
    /// From top to bottom.
    rows: RefCell<Vec<Row<N>>>,
    /// `selectedNodes`, the first selected first.
    selected: RefCell<Vec<N>>,
    make_row: RefCell<Maker<N>>,
    on_row: RefCell<Option<RowHook<N>>>,
    on_select: RefCell<Option<SelectHook<N>>>,
    on_double_click: RefCell<Option<Hook<N>>>,
    /// `selectableNodeFilter`.
    is_selectable: RefCell<Option<Check<N>>>,
    /// `clickToExpand` and `clickToExpandFilter`.
    click_expands: RefCell<Option<Check<N>>>,
    reordering: RefCell<Option<Rc<Reordering<N>>>>,
    /// `dragCandidate` — the row the button went down on.
    pressed: RefCell<Option<N>>,
    /// `dropTargetNode`, `dropMode` and `dropValid`.
    drop: RefCell<Option<(Reorder<N>, bool)>>,
}

impl TreeList<ValueNode> {
    /// `new TreeList()` as a file has it. The rows say what their keys are.
    pub fn of_values(kit: &Toolkit) -> Self {
        let tools = kit.clone();
        Self::new(kit, move |node: &ValueNode| match node.key() {
            Value::String(key) => tools.tree_text_row(key.as_str()),
            key => tools.tree_text_row(Text::literal(key.to_string())),
        })
    }
}

impl<N: ITreeNode + 'static> TreeList<N> {
    /// `new TreeList()` and `setNodeUISupplier`: `make_row` is what a node looks like, to the right of its
    /// arrow. `iconTextTemplate` is [`Toolkit::icon_row`] and `textTemplate` is [`Toolkit::tree_text_row`].
    pub fn new(kit: &Toolkit, make_row: impl Fn(&N) -> UIElement + 'static) -> Self {
        Self {
            kit: kit.clone(),
            own: Own::default(),
            options: Cell::default(),
            root: RefCell::new(None),
            rows: RefCell::new(Vec::new()),
            selected: RefCell::new(Vec::new()),
            make_row: RefCell::new(Rc::new(make_row)),
            on_row: RefCell::new(None),
            on_select: RefCell::new(None),
            on_double_click: RefCell::new(None),
            is_selectable: RefCell::new(None),
            click_expands: RefCell::new(None),
            reordering: RefCell::new(None),
            pressed: RefCell::new(None),
            drop: RefCell::new(None),
        }
    }

    // ---- what it shows ----

    /// `getRoot`.
    pub fn root(&self) -> Option<N> {
        self.root.borrow().clone()
    }

    /// `setRoot` — shows another tree, or none. Nothing in it is unfolded.
    pub fn set_root(&self, root: Option<N>) -> &Self {
        self.root.replace(root);
        self.reload();
        self
    }

    /// The options there are.
    pub fn options(&self) -> TreeOptions {
        self.options.get()
    }

    /// `setFlattenRoot`, `setStaticTree` and their like. Folds everything.
    pub fn set_options(&self, options: TreeOptions) -> &Self {
        self.options.set(options);
        if let Some(own) = self.own.get() {
            let layout = own.layout();
            if options.fits_content {
                layout.width(Length::Auto).min_width(FULL);
                // Or else they would be stretched to be as wide as what they are in.
                layout.align_self(Some(AlignItems::FlexStart));
                layout.align_items(Some(AlignItems::FlexStart));
            } else {
                layout.width(FULL);
                layout.unset(P::MIN_WIDTH);
                layout.unset(P::ALIGN_SELF);
                layout.unset(P::ALIGN_ITEMS);
            }
        }
        self.reload();
        self
    }

    /// `setNodeUISupplier`.
    pub fn set_row(&self, make: impl Fn(&N) -> UIElement + 'static) -> &Self {
        self.make_row.replace(Rc::new(make));
        self.reload();
        self
    }

    /// `setOnNodeUICreated` — called with every row that is made, before it is shown. It may give the node
    /// children, and fold and unfold others.
    pub fn on_row(&self, listener: impl Fn(&N, &UIElement) + 'static) -> &Self {
        self.on_row.replace(Some(Rc::new(listener)));
        self.reload();
        self
    }

    /// `getNodeUIs` — the nodes that have a row now, from top to bottom, with it.
    pub fn rows(&self) -> Vec<(N, UIElement)> {
        let rows = self.rows.borrow();
        let pair = |row: &Row<N>| (row.node.clone(), row.element.clone());
        rows.iter().map(pair).collect()
    }

    /// `reloadList` — makes every row anew, and forgets what was unfolded and selected.
    pub fn reload(&self) -> &Self {
        let gone = self.rows.take();
        for row in &gone {
            row.element.remove_self();
        }
        self.set_selected([], true);
        self.sync();
        self
    }

    /// `checkExpandedChildrenValid` and `rediffChildren` — makes the rows those of the tree as it is now.
    fn sync(&self) {
        let Some(own) = self.own.get() else {
            return;
        };
        // Held until the end. A node may know its parent only while something holds that, and whether two
        // nodes are the same can depend on it.
        let before = self.rows.borrow().clone();
        let mut old: VecDeque<Row<N>> = before.iter().cloned().collect();
        let mut rows = Vec::with_capacity(before.len());
        let mut made = Vec::new();
        let root = self.root();
        let mut open: Vec<(N, usize)> = match &root {
            Some(root) if self.options.get().hides_root => below(root, 0).collect(),
            Some(root) => vec![(root.clone(), 0)],
            None => Vec::new(),
        };
        while let Some((node, depth)) = open.pop() {
            let known = old.iter().position(|row| row.node == node);
            let row = match known.and_then(|at| old.remove(at)) {
                // The latest of two that are the same.
                Some(row) => Row { node, ..row },
                None => {
                    let row = self.make(&own, node, depth);
                    made.push(row.clone());
                    row
                }
            };
            if row.is_expanded {
                open.extend(below(&row.node, depth + 1));
            }
            rows.push(row);
        }
        self.rows.replace(rows);
        for row in &old {
            own.remove_child(&row.element);
        }
        // Whoever is told from here on may unfold something, and be back in here. So each of these steps
        // goes by the rows there are, and not by those it began with.
        let listener = self.on_row.borrow().clone();
        if let Some(listener) = listener {
            for row in &made {
                listener(&row.node, &row.element);
            }
        }
        let rows = self.rows.borrow().clone();
        for (index, row) in rows.iter().enumerate() {
            if row.element.parent().is_none() {
                own.add_child_at(&row.element, index);
                row.element.mark_as_internal();
            }
        }
        let order: Vec<_> = rows.iter().map(|row| row.element.clone()).collect();
        if own.children() != order {
            own.reorder_children(&order);
        }
        self.keep_selected(&old, &rows);
        self.repaint();
    }

    /// What has no row any more is not selected any more either.
    fn keep_selected(&self, gone: &VecDeque<Row<N>>, rows: &[Row<N>]) {
        let selected = self.selected();
        let kept = selected.iter().filter(|node| {
            let is_in = |row: &Row<N>| row.node == **node;
            !gone.iter().any(is_in) || rows.iter().any(is_in)
        });
        let latest = |node: &N| {
            let row = rows.iter().find(|row| row.node == *node);
            row.map_or(node, |row| &row.node).clone()
        };
        let kept: Vec<_> = kept.map(latest).collect();
        let has_changed = kept.len() != selected.len();
        self.selected.replace(kept);
        if has_changed {
            self.tell_selected();
        }
    }

    // ---- rows ----

    /// `createNodeUI`.
    fn make(&self, own: &UIElement, node: N, depth: usize) -> Row<N> {
        let element = self.kit.element(Plain);
        let layout = element.layout();
        layout.flex_direction(FlexDirection::Row).gap_all(2.0);
        layout.align_items(Some(AlignItems::Center));
        if self.options.get().fits_content {
            layout.min_width(FULL);
        } else {
            layout.width(FULL);
        }
        let arrow = self.kit.element(Plain);
        arrow.layout().margin_left(INDENT * depth as f32);
        arrow.layout().width(7.0).height(7.0);
        element.add_child(&arrow);
        let make_row = Rc::clone(&self.make_row.borrow());
        element.add_child(&make_row(&node));

        arrow.on(
            EventKind::MouseDown,
            method(own, |tree: &Self, event| {
                if let Some(node) = tree.arrow_of(event) {
                    tree.toggle(&node);
                }
            }),
        );
        // The arrow's clicks are its own: they neither select the row nor double-click it.
        for kind in [EventKind::Click, EventKind::DoubleClick] {
            arrow.on(
                kind,
                method(own, |tree: &Self, event| {
                    if tree.arrow_of(event).is_some() {
                        event.stop_propagation();
                    }
                }),
            );
        }
        element.on(EventKind::Click, method(own, Self::on_click));
        element.on(EventKind::DoubleClick, method(own, Self::on_double_clicked));
        element.on(
            EventKind::MouseDown,
            method(own, |tree: &Self, event| {
                let is_drag = event.button == 0 && tree.reordering.borrow().is_some();
                let node = tree.node_of(&event.current).filter(|_| is_drag);
                tree.pressed.replace(node);
            }),
        );
        element.on(
            EventKind::MouseUp,
            method(own, |tree: &Self, _| {
                tree.pressed.take();
            }),
        );
        element.on_capture(EventKind::MouseLeave, method(own, Self::on_leave));
        Row {
            node,
            element,
            arrow,
            is_expanded: false,
        }
    }

    fn node_of(&self, element: &UIElement) -> Option<N> {
        let rows = self.rows.borrow();
        let row = rows.iter().find(|row| row.element == *element)?;
        Some(row.node.clone())
    }

    /// The node an arrow was pressed for, when that is what folds it.
    fn arrow_of(&self, event: &UIEvent) -> Option<N> {
        let node = self.node_of(&event.current.parent()?)?;
        let is_own = event.button == 0 && !node.is_leaf() && !self.expands_on_click(&node);
        is_own.then_some(node)
    }

    /// The textures of the rows, which in Java are looked up while they are drawn.
    fn repaint(&self) {
        let Some(own) = self.own.get() else {
            return;
        };
        let rows = self.rows.borrow().clone();
        for row in &rows {
            let background = if self.is_selected(&row.node) {
                P::NODE_HOVER_BACKGROUND
            } else {
                P::NODE_BACKGROUND
            };
            row.element.style().set_background(own.texture(background));
            let arrow = match (row.node.is_leaf(), row.is_expanded) {
                (true, _) => Texture::default(),
                (false, true) => own.texture(P::EXPAND_ICON),
                (false, false) => own.texture(P::COLLAPSE_ICON),
            };
            row.arrow.style().set_background(arrow);
        }
    }

    /// `getHoveredNode`.
    pub fn hovered(&self) -> Option<N> {
        let rows = self.rows.borrow().clone();
        let row = rows
            .into_iter()
            .find(|row| row.element.is_self_or_child_hovered());
        row.map(|row| row.node)
    }

    // ---- folding ----

    /// `isNodeExpanded`.
    pub fn is_expanded(&self, node: &N) -> bool {
        let rows = self.rows.borrow();
        rows.iter().any(|row| row.is_expanded && row.node == *node)
    }

    /// `expandNode` and `collapseNode`. What is unfolded in it is folded with it. False when nothing
    /// changed: for a leaf, a node without a row, and one that is so already.
    pub fn set_expanded(&self, node: &N, is_expanded: bool) -> bool {
        {
            let mut rows = self.rows.borrow_mut();
            let row = rows.iter_mut().find(|row| row.node == *node);
            let Some(row) = row.filter(|row| row.is_expanded != is_expanded && !row.node.is_leaf())
            else {
                return false;
            };
            row.is_expanded = is_expanded;
        }
        self.sync();
        true
    }

    /// `toggleNodeExpanded`.
    pub fn toggle(&self, node: &N) -> bool {
        self.set_expanded(node, !self.is_expanded(node))
    }

    /// `expandNodeAlongPath` — unfolds everything `node` is in, so that it has a row.
    pub fn expand_along_path(&self, node: &N) {
        let mut above: Vec<_> = std::iter::successors(node.parent(), N::parent).collect();
        while let Some(node) = above.pop() {
            self.set_expanded(&node, true);
        }
    }

    /// `expandAllNodesIf` — unfolds `node` and everything in it that is `wanted`, and folds the rest. In
    /// something that is folded nobody asks.
    pub fn expand_if(&self, node: &N, wanted: &dyn Fn(&N) -> bool) {
        let is_wanted = wanted(node);
        self.set_expanded(node, is_wanted);
        if is_wanted {
            for child in node.children() {
                self.expand_if(&child, wanted);
            }
        }
    }

    /// `setClickToExpand` and `setClickToExpandFilter` — which nodes a click on their row unfolds, and not
    /// only one on their arrow. None do at first.
    pub fn set_click_expands(&self, does: impl Fn(&N) -> bool + 'static) -> &Self {
        self.click_expands.replace(Some(Rc::new(does)));
        self
    }

    /// `expandsOnClick`.
    pub fn expands_on_click(&self, node: &N) -> bool {
        let does = self.click_expands.borrow().clone();
        does.is_some_and(|does| does(node))
    }

    // ---- selecting ----

    /// `getSelected`, the first selected first.
    pub fn selected(&self) -> Vec<N> {
        self.selected.borrow().clone()
    }

    /// `isNodeSelected`.
    pub fn is_selected(&self, node: &N) -> bool {
        self.selected.borrow().contains(node)
    }

    /// `setSelected`, `addSelected` and `removeSelected`. A node does not have to have a row. One that has
    /// is taken as it is there.
    pub fn set_selected(&self, nodes: impl IntoIterator<Item = N>, notify: bool) -> &Self {
        let mut selected: Vec<N> = Vec::new();
        for node in nodes {
            let shown = self.rows.borrow().iter().find_map(|row| {
                let is_it = row.node == node;
                is_it.then(|| row.node.clone())
            });
            let node = shown.unwrap_or(node);
            if !selected.contains(&node) {
                selected.push(node);
            }
        }
        if *self.selected.borrow() == selected {
            return self;
        }
        self.selected.replace(selected);
        self.repaint();
        if notify {
            self.tell_selected();
        }
        self
    }

    fn tell_selected(&self) {
        let listener = self.on_select.borrow().clone();
        if let Some(listener) = listener {
            listener(&self.selected());
        }
    }

    /// `setOnSelectedChanged`.
    pub fn on_select(&self, listener: impl Fn(&[N]) + 'static) -> &Self {
        self.on_select.replace(Some(Rc::new(listener)));
        self
    }

    /// `setSelectableNodeFilter` — which nodes a click selects.
    pub fn set_selectable(&self, is_selectable: impl Fn(&N) -> bool + 'static) -> &Self {
        self.is_selectable.replace(Some(Rc::new(is_selectable)));
        self
    }

    /// `setOnDoubleClickNode`.
    pub fn on_double_click(&self, listener: impl Fn(&N) + 'static) -> &Self {
        self.on_double_click.replace(Some(Rc::new(listener)));
        self
    }

    /// `onNodeClicked`.
    fn on_click(&self, event: &mut UIEvent) {
        let Some(node) = self.node_of(&event.current) else {
            return;
        };
        let options = self.options.get();
        let expands = match event.button {
            0 => self.expands_on_click(&node),
            1 => options.right_click_expands,
            _ => false,
        };
        if expands {
            self.toggle(&node);
        }
        let is_selectable = self.is_selectable.borrow().clone();
        if event.button != 0 || is_selectable.is_some_and(|is_selectable| !is_selectable(&node)) {
            return;
        }
        let mut selected = self.selected();
        if options.is_multiple && event.modifiers.shift {
            if let Some(range) = selected.first().and_then(|first| siblings(first, &node)) {
                self.set_selected(range, true);
                return;
            }
            selected.clear();
        }
        if !options.is_multiple || !event.modifiers.ctrl {
            selected.clear();
        }
        match selected.iter().position(|other| *other == node) {
            Some(at) => {
                selected.remove(at);
            }
            None => selected.push(node),
        }
        self.set_selected(selected, true);
    }

    fn on_double_clicked(&self, event: &mut UIEvent) {
        let node = self.node_of(&event.current);
        let Some(node) = node.filter(|_| event.button == 0) else {
            return;
        };
        if self.options.get().double_click_expands {
            self.toggle(&node);
        }
        let listener = self.on_double_click.borrow().clone();
        if let Some(listener) = listener {
            listener(&node);
        }
    }

    // ---- dragging ----

    /// `setDraggable`, `setReorderValidator` and `setOnReorder` — lets rows be dragged onto others. `run`
    /// is called for a drop that `is_allowed`.
    pub fn set_reorder(
        &self,
        is_allowed: impl Fn(&Reorder<N>) -> bool + 'static,
        run: impl Fn(&Reorder<N>) + 'static,
    ) -> &Self {
        self.reordering.replace(Some(Rc::new(Reordering {
            is_allowed: Rc::new(is_allowed),
            run: Rc::new(run),
        })));
        self
    }

    /// The pointer left what it was on. With the button down on this row, that drags it.
    fn on_leave(&self, event: &mut UIEvent) {
        let node = self.node_of(&event.current);
        if node.is_none() || *self.pressed.borrow() != node {
            return;
        }
        if event.current.is_self_or_child_hovered() {
            return;
        }
        let Some(node) = self.pressed.take() else {
            return;
        };
        // One of several that are selected takes the others along.
        let selected = self.selected();
        let dragged = if selected.contains(&node) {
            selected
        } else {
            vec![node]
        };
        let drag = Drag::new(DraggedNodes(dragged), Texture::default());
        event.current.start_drag(drag);
    }

    /// Whether what is dragged are rows of this list.
    fn dragged(&self, event: &UIEvent) -> Option<Vec<N>> {
        let (own, drag) = (self.own.get()?, event.drag.as_ref()?);
        let is_own = own.is_ancestor_of(drag.source.as_ref()?);
        let DraggedNodes(nodes) = drag.object::<DraggedNodes<N>>().filter(|_| is_own)?;
        Some(nodes.clone())
    }

    /// `updateDropTarget` — finds the row by how far down the pointer is and not by what is under it, so
    /// that there is one between two rows as well.
    fn on_drag_over(&self, event: &mut UIEvent) {
        let (Some(own), Some(dragged)) = (self.own.get(), self.dragged(event)) else {
            return;
        };
        let at = own.to_local(event.position);
        let (start, size) = (own.content_position(), own.content_size());
        let is_over = at.cmpge(start).all() && at.cmplt(start + size).all();
        let rows = self.rows.borrow().clone();
        let below = rows
            .iter()
            .rposition(|row| row.element.position().y <= at.y);
        let row = rows.get(below.unwrap_or(0)).filter(|_| is_over);
        let drop = row.map(|row| {
            let third = row.element.size().y / 3.0;
            let mode = match at.y - row.element.position().y {
                y if y < third => DropMode::Before,
                y if y < third * 2.0 => DropMode::Into,
                _ => DropMode::After,
            };
            Reorder {
                dragged,
                target: row.node.clone(),
                mode,
            }
        });
        // Never onto one that is being dragged.
        let drop = drop.filter(|drop| !drop.dragged.contains(&drop.target));
        let reordering = self.reordering.borrow().clone();
        let drop = drop.zip(reordering).map(|(drop, reordering)| {
            let is_allowed = (reordering.is_allowed)(&drop);
            (drop, is_allowed)
        });
        self.drop.replace(drop);
    }

    fn on_drop(&self, event: &mut UIEvent) {
        if self.dragged(event).is_none() {
            return;
        }
        let drop = self.drop.take().filter(|(_, is_allowed)| *is_allowed);
        let reordering = self.reordering.borrow().clone();
        if let Some(((drop, _), reordering)) = drop.zip(reordering) {
            (reordering.run)(&drop);
        }
    }

    /// Where what is dragged would go if it were let go now, and whether it may.
    pub fn drop_target(&self) -> Option<(Reorder<N>, bool)> {
        self.drop.borrow().clone()
    }

    /// `createDraggingOverlay` — the line between two rows, or the box around one, that shows that. It is
    /// white where the drop is allowed and red where not, both half transparent.
    pub fn drop_indicator(&self) -> Option<(Area, bool)> {
        let (drop, is_allowed) = self.drop_target()?;
        let rows = self.rows.borrow();
        let row = rows.iter().find(|row| row.node == drop.target)?;
        let (at, size) = (row.element.position(), row.element.size());
        let line = Vec2::new(size.x, 1.0);
        let area = match drop.mode {
            DropMode::Before => (at - Vec2::Y, line),
            DropMode::Into => (at, size),
            DropMode::After => (at + Vec2::Y * size.y, line),
        };
        Some((area, is_allowed))
    }
}

/// The children of a node, the last first, for a stack.
fn below<N: ITreeNode>(node: &N, depth: usize) -> impl Iterator<Item = (N, usize)> {
    let children = node.children().into_iter().rev();
    children.map(move |child| (child, depth))
}

/// The nodes from `first` to `last`, whichever is above. `None` when they are not siblings.
fn siblings<N: ITreeNode>(first: &N, last: &N) -> Option<Vec<N>> {
    let siblings = first.parent()?.children();
    let place = |node: &N| siblings.iter().position(|sibling| sibling == node);
    let (from, to) = (place(first)?, place(last)?);
    let mut range = siblings[from.min(to)..=from.max(to)].to_vec();
    // The one it is counted from stays the first.
    if to < from {
        range.reverse();
    }
    Some(range)
}

impl<N: ITreeNode + 'static> Widget for TreeList<N> {
    fn element_name(&self) -> &str {
        "tree-list"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.layout().width(FULL).gap_all(1.0);
        let style = element.style();
        style.set(P::NODE_HOVER_BACKGROUND, texture(skin::BLUE));
        style.set(P::COLLAPSE_ICON, texture(skin::RIGHT_S_WHITE));
        style.set(P::EXPAND_ICON, texture(skin::DOWN_S_WHITE));
        // At the list, so that one place shows where a drop goes, and it is gone when the drag is.
        element.on_capture(EventKind::DragEnter, method(element, Self::on_drag_over));
        element.on(EventKind::DragUpdate, method(element, Self::on_drag_over));
        element.on_capture(
            EventKind::DragLeave,
            method(element, |own: &Self, event| {
                let to = event.related.as_ref();
                if to.is_none_or(|to| !event.current.is_ancestor_of(to)) {
                    own.drop.take();
                }
            }),
        );
        element.on(EventKind::DragPerform, method(element, Self::on_drop));
        element.on_capture(
            EventKind::DragEnd,
            method(element, |own: &Self, _| {
                own.drop.take();
            }),
        );
        element.on(
            EventKind::Tick,
            method(element, |own: &Self, _| {
                if !own.options.get().is_static {
                    own.sync();
                }
            }),
        );
        watch(element, STYLE[0].1, Self::repaint);
        self.sync();
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        STYLE
    }
}

const STYLE: &[StyleGroup] = &[(
    "TreeListStyle",
    &[
        P::NODE_BACKGROUND,
        P::NODE_HOVER_BACKGROUND,
        P::COLLAPSE_ICON,
        P::EXPAND_ICON,
    ],
)];

impl Toolkit {
    /// `TreeList.textTemplate` for one node — a [`text_row`](Self::text_row) that takes the room beside the
    /// arrow. By itself a line has no width, for it is only as wide as it is told to be.
    pub fn tree_text_row(&self, text: impl Into<Text>) -> UIElement {
        let row = self.text_row(text);
        row.layout().flex(Some(1.0));
        row
    }

    /// `UIElementProvider.iconText` for one candidate, as `TreeList.iconTextTemplate` has it, and with no
    /// icon `optionalIconText` — a picture and a line that rolls while it is under the pointer.
    pub fn icon_row(&self, icon: Option<Texture>, text: impl Into<Text>) -> UIElement {
        let row = self.element(Plain);
        let layout = row.layout();
        layout.flex_direction(FlexDirection::Row).gap_all(2.0);
        layout.height(10.0).flex(Some(1.0));
        if let Some(icon) = icon {
            let picture = self.element(Plain);
            picture.layout().height(FULL).aspect_ratio(Some(1.0));
            picture.style().set_background(icon);
            row.add_child(&picture);
        }
        let label = self.element(TextElement::new(self));
        label.layout().height(FULL).flex(Some(1.0));
        let style = label.style();
        style.set(P::TEXT_WRAP, TextWrap::HoverRoll);
        style.set(P::VERTICAL_ALIGN, Vertical::Center);
        style.set_overflow_visible(false);
        if let Some(widget) = label.widget::<TextElement>() {
            widget.set_text(text);
        }
        row.add_child(&label);
        row
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Instant;

    use serde_json::json;

    use super::super::super::util::{FileNode, TreeBuilder};
    use super::super::fixture::{Bench, CTRL, NONE, SHIFT, click, drag, of};
    use super::*;
    use crate::gui::ui::widget::ModularUI;
    use crate::utils::assets::{AssetFiles, AssetMounts, PackAssets};
    use crate::utils::scope::Scope;

    type Node = TreeNode<&'static str, ()>;

    /// `root` with `a` (`a1`, `a2` with `deep`) and `b` in it, and `c`.
    fn tree() -> Node {
        let mut tree = TreeBuilder::new("root");
        tree.branch("a", |a| {
            a.leaf("a1", ());
            a.branch("a2", |a2| {
                a2.leaf("deep", ());
            });
        })
        .leaf("b", ())
        .leaf("c", ());
        tree.build()
    }

    fn list(bench: &Bench, root: &Node) -> (UIElement, ModularUI) {
        let tools = bench.tools.clone();
        let make = move |node: &Node| tools.icon_row(None, *node.key());
        let element = bench.tools.element(TreeList::new(&bench.tools, make));
        of::<TreeList<Node>>(&element).set_root(Some(root.clone()));
        (element.clone(), bench.show(&element))
    }

    fn keys(element: &UIElement) -> String {
        let rows = of::<TreeList<Node>>(element).rows();
        let keys: Vec<_> = rows.iter().map(|(node, _)| *node.key()).collect();
        assert_eq!(rows.len(), element.children().len());
        keys.join(" ")
    }

    fn selected(element: &UIElement) -> String {
        let nodes = of::<TreeList<Node>>(element).selected();
        let keys: Vec<_> = nodes.iter().map(|node| *node.key()).collect();
        keys.join(" ")
    }

    /// The middle of the row of that key.
    fn place(element: &UIElement, key: &str) -> Vec2 {
        let rows = of::<TreeList<Node>>(element).rows();
        let row = rows.into_iter().find(|(node, _)| *node.key() == key);
        let row = row.unwrap().1;
        row.position() + row.size() / 2.0
    }

    #[test]
    fn a_branch_is_unfolded_and_folded_by_its_arrow() {
        let bench = Bench::new();
        let root = tree();
        let (element, ui) = list(&bench, &root);
        assert_eq!(keys(&element), "root");
        let arrow = |key: &str, indent: f32| {
            click(&ui, indent + 3.0, place(&element, key).y);
            ui.settle();
        };
        arrow("root", 0.0);
        assert_eq!(keys(&element), "root a b c");
        arrow("a", 5.0);
        assert_eq!(keys(&element), "root a a1 a2 b c");
        arrow("a2", 10.0);
        assert_eq!(keys(&element), "root a a1 a2 deep b c");
        assert_eq!(selected(&element), "", "the arrow does not select");
        arrow("b", 5.0);
        assert_eq!(selected(&element), "b", "one of a leaf is nothing special");

        let tree = of::<TreeList<Node>>(&element);
        assert!(tree.is_expanded(&root) && !tree.is_expanded(&root.child(&"b").unwrap()));
        arrow("root", 0.0);
        assert_eq!(
            (keys(&element).as_str(), &*selected(&element)),
            ("root", "")
        );
        arrow("root", 0.0);
        assert_eq!(keys(&element), "root a b c", "what was in it is folded too");
        assert!(
            !tree.set_expanded(&root.child(&"b").unwrap(), true),
            "a leaf"
        );
        assert!(!tree.set_expanded(&root, true), "it is already");
    }

    #[test]
    fn a_tree_without_its_root_starts_with_what_is_in_that() {
        let bench = Bench::new();
        let root = tree();
        let (element, ui) = list(&bench, &root);
        let own = of::<TreeList<Node>>(&element);
        own.set_options(TreeOptions {
            hides_root: true,
            ..TreeOptions::default()
        });
        ui.settle();
        assert_eq!(keys(&element), "a b c");
        let arrow = element.children()[0].children()[0].position();
        assert_eq!(arrow.x, 0.0, "not further in for the root");
        let deep = root
            .flatten()
            .into_iter()
            .find(|node| *node.key() == "deep");
        own.expand_along_path(&deep.unwrap());
        assert_eq!(keys(&element), "a a1 a2 deep b c");
        own.expand_if(&root.child(&"a").unwrap(), &|node| *node.key() == "a");
        assert_eq!(keys(&element), "a a1 a2 b c");

        own.set_root(None);
        assert_eq!((keys(&element).as_str(), own.root().is_none()), ("", true));
        ui.tick();
        assert!(ui.settle());
        assert_eq!(element.size().y, 0.0);
    }

    #[test]
    fn the_list_follows_a_tree_that_changes_and_keeps_its_rows() {
        let bench = Bench::new();
        let root = tree();
        let (element, ui) = list(&bench, &root);
        let own = of::<TreeList<Node>>(&element);
        let a = root.child(&"a").unwrap();
        own.expand_if(&root, &|_| true);
        own.set_selected([a.child(&"a1").unwrap(), root.child(&"c").unwrap()], false);
        let heard = Rc::new(Cell::new(0));
        let count = Rc::clone(&heard);
        own.on_select(move |_| count.set(count.get() + 1));
        let row = element.children()[1].clone();

        a.remove_child(&"a1");
        a.create_child("a3");
        root.create_child("d").create_child("d1");
        assert_eq!(keys(&element), "root a a1 a2 deep b c", "not before a tick");
        ui.tick();
        assert_eq!(keys(&element), "root a a2 deep a3 b c d");
        assert_eq!(element.children()[1], row, "it is the same one");
        assert_eq!((selected(&element).as_str(), heard.get()), ("c", 1));
        ui.tick();
        assert_eq!(heard.get(), 1);

        // One that loses all its children has nothing to unfold.
        a.child(&"a2").unwrap().remove_child(&"deep");
        ui.tick();
        assert_eq!(keys(&element), "root a a2 a3 b c d");
        let arrow = element.children()[2].children()[0].clone();
        ui.settle();
        assert_eq!(arrow.style().background(), Texture::default());

        own.set_options(TreeOptions {
            is_static: true,
            ..TreeOptions::default()
        });
        root.create_child("e");
        own.set_expanded(&root, true);
        root.create_child("f");
        ui.tick();
        assert_eq!(keys(&element), "root a b c d e");
    }

    #[test]
    fn whoever_hears_of_a_row_can_unfold_others_and_give_it_children() {
        let bench = Bench::new();
        let root = tree();
        let (element, ui) = list(&bench, &root);
        let own = of::<TreeList<Node>>(&element);
        own.set_expanded(&root, true);
        root.child(&"b").unwrap().create_child("b1");
        let (list, b) = (element.downgrade(), root.child(&"b").unwrap());
        own.on_row(move |node, _| {
            let list = list.upgrade().unwrap();
            match *node.key() {
                "a1" => assert!(of::<TreeList<Node>>(&list).set_expanded(&b, true)),
                "c" if node.is_leaf() => {
                    node.create_child("c1");
                }
                _ => {}
            }
        });
        own.set_expanded(&root, true);
        assert_eq!(keys(&element), "root a b c");
        own.set_expanded(&root.child(&"a").unwrap(), true);
        assert_eq!(keys(&element), "root a a1 a2 b b1 c");
        own.set_expanded(&root.child(&"c").unwrap(), true);
        ui.tick();
        assert_eq!(keys(&element), "root a a1 a2 b b1 c c1");
    }

    #[test]
    fn clicks_select_one_several_or_a_range() {
        let bench = Bench::new();
        let root = tree();
        let (element, ui) = list(&bench, &root);
        let own = of::<TreeList<Node>>(&element);
        own.expand_if(&root, &|_| true);
        ui.settle();
        let select = |key: &str, modifiers| {
            ui.set_modifiers(modifiers);
            let at = place(&element, key);
            click(&ui, at.x, at.y);
            selected(&element)
        };
        assert_eq!(select("a", NONE), "a");
        assert_eq!(select("b", CTRL), "b", "only one at a time");
        let lit = element.children()[5].style().background();
        assert_eq!(lit, texture(skin::BLUE));

        own.set_options(TreeOptions {
            is_multiple: true,
            ..TreeOptions::default()
        });
        own.expand_if(&root, &|_| true);
        ui.settle();
        assert_eq!(select("c", NONE), "c");
        assert_eq!(select("a1", CTRL), "c a1");
        assert_eq!(select("a1", CTRL), "c");
        assert_eq!(select("a", SHIFT), "c b a");
        assert_eq!(select("b", SHIFT), "c b", "from the same one");
        assert_eq!(select("deep", SHIFT), "deep", "they are not siblings");
        own.set_selectable(|node| node.is_leaf());
        assert_eq!(select("a", NONE), "deep");
    }

    #[test]
    fn a_click_on_the_row_can_unfold_it() {
        let bench = Bench::new();
        let root = tree();
        let (element, ui) = list(&bench, &root);
        let own = of::<TreeList<Node>>(&element);
        let opened: Rc<RefCell<Vec<&str>>> = Rc::default();
        let log = Rc::clone(&opened);
        own.on_double_click(move |node| log.borrow_mut().push(node.key()));
        click(&ui, 50.0, 5.0);
        assert_eq!(keys(&element), "root");
        click(&ui, 50.0, 5.0);
        assert_eq!(
            (keys(&element).as_str(), opened.take()),
            ("root a b c", vec!["root"])
        );

        own.set_click_expands(|node| *node.key() != "a");
        let press = |button, key: &str| {
            let at = place(&element, key);
            ui.mouse_moved(at);
            ui.mouse_pressed(at, button);
            ui.mouse_released(at, button, Instant::now());
            ui.settle();
            keys(&element)
        };
        assert_eq!(press(0, "a"), "root a b c");
        assert_eq!(press(1, "a"), "root a b c");
        own.set_options(TreeOptions {
            right_click_expands: true,
            ..TreeOptions::default()
        });
        ui.settle();
        assert_eq!(press(0, "root"), "root a b c");
        assert_eq!(press(1, "a"), "root a a1 a2 b c");
        assert_eq!(
            selected(&element),
            "root",
            "the right button does not select"
        );
    }

    #[test]
    fn rows_are_dragged_before_into_and_after_others() {
        let bench = Bench::new();
        let root = tree();
        let (element, ui) = list(&bench, &root);
        let own = of::<TreeList<Node>>(&element);
        own.set_expanded(&root, true);
        ui.settle();
        let place = |key: &str| place(&element, key);
        drag(&ui, place("c").into(), place("a").into());
        assert_eq!(own.drop_target(), None, "not until someone wants it");

        let drops: Rc<RefCell<Vec<String>>> = Rc::default();
        let log = Rc::clone(&drops);
        own.set_reorder(
            |drop| *drop.target.key() != "root",
            move |drop| {
                let dragged: Vec<_> = drop.dragged.iter().map(|node| *node.key()).collect();
                let line = format!("{dragged:?} {:?} {}", drop.mode, drop.target.key());
                log.borrow_mut().push(line);
            },
        );
        drag(&ui, place("c").into(), (place("a") - Vec2::Y * 4.0).into());
        drag(&ui, place("c").into(), place("a").into());
        drag(&ui, place("c").into(), (place("b") + Vec2::Y * 4.0).into());
        drag(&ui, place("c").into(), place("root").into());
        drag(&ui, place("c").into(), place("c").into());
        drag(&ui, place("c").into(), (90.0, 95.0));
        assert_eq!(
            drops.take(),
            [r#"["c"] Before a"#, r#"["c"] Into a"#, r#"["c"] After b"#]
        );

        // What it looks like on the way.
        ui.mouse_moved(place("c"));
        ui.mouse_pressed(place("c"), 0);
        ui.mouse_moved(place("a") + Vec2::Y * 4.0);
        let (row, size) = (
            element.children()[1].position(),
            element.children()[1].size(),
        );
        let line = (row + Vec2::Y * size.y, Vec2::new(size.x, 1.0));
        assert_eq!(own.drop_indicator(), Some((line, true)));
        ui.mouse_moved(place("root"));
        assert_eq!(
            own.drop_indicator().map(|(_, is_allowed)| is_allowed),
            Some(false)
        );
        ui.mouse_moved(Vec2::new(90.0, 95.0));
        assert_eq!(own.drop_indicator(), None);
        ui.mouse_released(Vec2::new(90.0, 95.0), 0, Instant::now());
        assert_eq!(drops.take(), [""; 0]);
    }

    #[test]
    fn a_list_as_wide_as_its_rows() {
        let bench = Bench::new();
        let root = tree();
        let (element, ui) = list(&bench, &root);
        assert_eq!(element.size().x, 200.0);
        let own = of::<TreeList<Node>>(&element);
        let kit = &bench.tools;
        let wide = kit.clone();
        own.set_row(move |_| {
            let row = wide.element(Plain);
            row.layout().width(300.0).height(5.0);
            row
        });
        own.set_options(TreeOptions {
            fits_content: true,
            ..TreeOptions::default()
        });
        ui.settle();
        assert_eq!(element.size().x, 309.0, "with the arrow and the gap");
        own.set_options(TreeOptions::default());
        ui.settle();
        assert_eq!(element.size().x, 200.0);
    }

    #[test]
    fn a_file_has_a_tree_of_values() {
        let bench = Bench::new();
        let element = bench.load("<tree-list/>");
        let root = ValueNode::new(json!("root"));
        root.create_child(json!(5)).set_content(json!({ "any": 1 }));
        let own = of::<TreeList<ValueNode>>(&element);
        own.set_root(Some(root.clone())).set_expanded(&root, true);
        bench.show(&element);
        assert_eq!(element.children().len(), 2);
        let copy = bench.copy(&element);
        assert_eq!(copy.children().len(), 0, "the tree is not in the file");
    }

    #[test]
    fn a_list_of_files_follows_the_disk() {
        let dir = std::env::temp_dir().join(format!("ldlib2-treelist-{}", std::process::id()));
        fs::create_dir_all(dir.join("sub").join("inner")).unwrap();
        let remove = dir.clone();
        let _scope = Scope::new(move || {
            let _ = fs::remove_dir_all(remove);
        });
        fs::write(dir.join("sub").join("inner").join("x.txt"), "").unwrap();
        let files = Rc::new(AssetFiles {
            mounts: AssetMounts::new(&dir),
            packs: PackAssets::default(),
        });
        let bench = Bench::new();
        let tools = bench.tools.clone();
        let make = move |node: &FileNode| tools.icon_row(None, &*node.name());
        let element = bench.tools.element(TreeList::new(&bench.tools, make));
        let own = of::<TreeList<FileNode>>(&element);
        let root = FileNode::new(&dir, files);
        own.set_root(Some(root.clone())).expand_if(&root, &|_| true);
        let ui = bench.show(&element);
        let names = || -> Vec<String> {
            let rows = own.rows();
            let names = rows[1..].iter().map(|(node, _)| node.name().into_owned());
            names.collect()
        };
        assert_eq!(names(), ["sub", "inner", "x.txt"]);
        own.set_selected([own.rows()[3].0.clone()], false);

        // Every listing makes new nodes, which are the same as those there were.
        let before = element.children();
        for (node, _) in own.rows() {
            node.invalidate();
        }
        ui.tick();
        for (node, _) in own.rows() {
            node.invalidate();
        }
        ui.tick();
        assert_eq!(element.children(), before);
        assert_eq!(own.selected().len(), 1);

        fs::remove_file(dir.join("sub").join("inner").join("x.txt")).unwrap();
        fs::write(dir.join("a.txt"), "").unwrap();
        for (node, _) in own.rows() {
            node.invalidate();
        }
        ui.tick();
        assert_eq!(names(), ["sub", "inner", "a.txt"]);
        assert!(own.selected().is_empty());
    }
}
