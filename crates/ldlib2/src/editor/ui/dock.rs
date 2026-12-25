//! `SplittableWindow`, what a `ViewContainer` knows, and `EditorLayout` — which view is where.
//!
//! # A value
//!
//! In Java the split tree *is* the widgets. Every way to change it has to move live elements from slot to
//! slot in the right order, and most of `SplittableWindow`'s 870 lines are about doing that halfway and
//! coming back: `rebuildInternal`, `replaceContentWith`, `promoteSelfTo`, `collapseToEmptyContainer`,
//! `removeSplitWindow`, the `MaximizeState` that remembers which slots it hid. `ViewContainer` then has a
//! list of its views besides the one in its tab view, and `EditorLayout` a third, with a path of `f` and `s`
//! to say which leaf it means.
//!
//! Here a [`Dock`] is a tree of numbers and ids. All of the above is one function, [`prune`], and a save is
//! the same tree with names in it, [`LayoutNode`]. [`DockArea`](super::area::DockArea) makes the elements be
//! what it says.
//!
//! | Java | Here |
//! |---|---|
//! | `splitNew`, `splitWith`, `tryMoveToNewWindow` | [`Dock::split`], [`Dock::open`] |
//! | `addView`, `addViewAt`, `removeView`, `onWindowsEmpty` | [`Dock::insert`], [`Dock::remove`] |
//! | `getLeftTop` and its three likes | [`Dock::at`], for a [`Place`] |
//! | `maximize`, `restoreMaximized`, `collapse`, `expand` | [`Dock::toggle_maximized`], [`Dock::restore`], [`Dock::set_folded`] |
//! | `getLayoutConfig`, `captureSlots`, `rebuildFromLayoutConfig` | [`Dock::layout`], [`Dock::from_layout`] |
//! | `locateSavedSlot`, `createOneStepSavedSlot` | [`Dock::seat`] |
//!
//! # What was dropped
//!
//! - `immortal`. Every window Java makes immortal has an anchor or is a root, and those stay anyway.
//! - The anchor of the root, which is always the root.
//! - `SplitStyle`: how far an edge goes could be set by a stylesheet for each window. It is [`LIMITS`].
//! - `viewFilter`, for a dock inside another one's view. A [`ViewId`] means nothing to another dock, so
//!   neither takes the other's.
//!
//! # Deviations
//!
//! - Closing a pane somewhere else does not end a maximized one. Java has to, for its slots move.
//! - Panes in panes go [`MAX_DEPTH`] deep, and then a split is another tab. A file can ask for more than the
//!   elements can be nested, and the views in there would be lost.
//! - An anchor two windows have after one took in the other goes to the outer. In Java the inner window is
//!   then still where views are put, and nowhere to be seen.

use std::mem;

use serde::{Deserialize, Serialize};

use super::ViewId;
use crate::gui::ui::elements::keywords::Axis;

/// `minPercentage` and `maxPercentage` — how much of a split the first half can have.
pub const LIMITS: (f32, f32) = (5.0, 95.0);
/// `PropertyRegistry.PERCENTAGE`, at first.
const HALF: f32 = 50.0;
/// How many splits can be in each other.
pub const MAX_DEPTH: usize = 16;

/// `ANCHOR_LEFT` — the window up left, for what is picked from.
pub const LEFT: &str = "left";
/// `ANCHOR_RIGHT` — for the inspector and the history.
pub const RIGHT: &str = "right";
/// `ANCHOR_CENTER` — for what is worked on.
pub const CENTER: &str = "center";
/// `ANCHOR_BOTTOM` — for the resources.
pub const BOTTOM: &str = "bottom";

// ---- parts ----

/// Which pane or split it is, for as long as it is there. It goes with what is in it, and an anchor stays
/// where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId(pub(super) u32);

/// `YogaEdge` — the side of a pane something is dropped at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// `TOP`.
    Top,
    /// `BOTTOM`.
    Bottom,
    /// `LEFT`.
    Left,
    /// `RIGHT`.
    Right,
}

impl Edge {
    /// Whether what is dropped there comes first.
    fn is_first(self) -> bool {
        matches!(self, Self::Top | Self::Left)
    }

    fn axis(self) -> Axis {
        match self {
            Self::Top | Self::Bottom => Axis::Vertical,
            Self::Left | Self::Right => Axis::Horizontal,
        }
    }
}

/// The `Supplier<ViewContainer>` of `placeView` — where a view goes by itself: a corner of the window with
/// that anchor, or of all of it when there is none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// `getAnchorId`.
    pub anchor: String,
    /// `getRightTop` and `getRightBottom`.
    pub is_right: bool,
    /// `getLeftBottom` and `getRightBottom`.
    pub is_bottom: bool,
}

impl Place {
    /// `getLeftTop` of an anchor.
    pub fn new(anchor: &str) -> Self {
        Self {
            anchor: anchor.to_owned(),
            is_right: false,
            is_bottom: false,
        }
    }
}

/// `ViewContainer`, without the elements — a leaf: some tabs, one of them in front.
#[derive(Clone, Debug, PartialEq)]
pub struct Pane {
    id: NodeId,
    views: Vec<ViewId>,
    /// `TabView.selectionHistory`, the latest last. That one is in front.
    recent: Vec<ViewId>,
    is_folded: bool,
}

impl Pane {
    fn new(id: NodeId) -> Self {
        Self {
            id,
            views: Vec::new(),
            recent: Vec::new(),
            is_folded: false,
        }
    }

    /// Which one it is.
    pub fn id(&self) -> NodeId {
        self.id
    }

    /// `getAllViews`, in the order of their tabs.
    pub fn views(&self) -> &[ViewId] {
        &self.views
    }

    /// The view in front. Any there are, one is.
    pub fn selected(&self) -> Option<ViewId> {
        self.recent.last().copied()
    }

    /// `isCollapse` — only a strip with a button of it is seen.
    pub fn is_folded(&self) -> bool {
        self.is_folded
    }

    fn add(&mut self, view: ViewId, index: usize) {
        self.views.insert(index.min(self.views.len()), view);
        if self.recent.is_empty() {
            self.recent.push(view);
        }
    }

    fn take(&mut self, view: ViewId) {
        self.views.retain(|other| *other != view);
        self.recent.retain(|other| *other != view);
        if self.recent.is_empty() {
            self.recent.extend(self.views.first());
        }
    }

    fn select(&mut self, view: ViewId) {
        self.recent.retain(|other| *other != view);
        self.recent.push(view);
    }
}

/// `SplitView`, without the elements — two windows with an edge between them.
#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    id: NodeId,
    /// `SplitView.Vertical` is one over the other.
    pub axis: Axis,
    /// `getPercentage` — how much of it the first has.
    pub percentage: f32,
    /// `getFirst`.
    pub first: Box<Node>,
    /// `getSecond`.
    pub second: Box<Node>,
}

impl Split {
    /// Which one it is.
    pub fn id(&self) -> NodeId {
        self.id
    }
}

/// What a [`Node`] is.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// `getViewContainer`.
    Pane(Pane),
    /// `isSplit`.
    Split(Split),
}

/// `SplittableWindow`.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    anchor: Option<String>,
    /// What is in it.
    pub content: Content,
}

impl Node {
    fn plain(content: Content) -> Self {
        Self {
            anchor: None,
            content,
        }
    }

    /// `getAnchorId`. One that has an anchor stays when it is empty.
    pub fn anchor(&self) -> Option<&str> {
        self.anchor.as_deref()
    }

    fn collect_panes<'a>(&'a self, found: &mut Vec<&'a Pane>) {
        match &self.content {
            Content::Pane(pane) => found.push(pane),
            Content::Split(split) => {
                split.first.collect_panes(found);
                split.second.collect_panes(found);
            }
        }
    }

    /// Every pane in it, the first first.
    pub fn panes(&self) -> Vec<&Pane> {
        let mut found = Vec::new();
        self.collect_panes(&mut found);
        found
    }

    /// The node with that pane, and in how many splits it is.
    fn find(&mut self, pane: NodeId, depth: usize) -> Option<(&mut Self, usize)> {
        if matches!(&self.content, Content::Pane(own) if own.id == pane) {
            return Some((self, depth));
        }
        match &mut self.content {
            Content::Pane(_) => None,
            Content::Split(split) => {
                let first = split.first.find(pane, depth + 1);
                first.or_else(|| split.second.find(pane, depth + 1))
            }
        }
    }

    fn find_split(&mut self, id: NodeId) -> Option<&mut Split> {
        let Content::Split(split) = &mut self.content else {
            return None;
        };
        if split.id == id {
            return Some(split);
        }
        let first = split.first.find_split(id);
        first.or_else(|| split.second.find_split(id))
    }

    /// `findAnchorWindow`.
    fn anchored(&self, anchor: &str) -> Option<&Self> {
        if self.anchor() == Some(anchor) {
            return Some(self);
        }
        match &self.content {
            Content::Split(split) => {
                let first = split.first.anchored(anchor);
                first.or_else(|| split.second.anchored(anchor))
            }
            Content::Pane(_) => None,
        }
    }

    /// `getLeftTop`, `getLeftBottom`, `getRightTop` and `getRightBottom`.
    fn corner(&self, is_right: bool, is_bottom: bool) -> &Pane {
        match &self.content {
            Content::Pane(pane) => pane,
            Content::Split(split) => {
                let is_second = match split.axis {
                    Axis::Horizontal => is_right,
                    Axis::Vertical => is_bottom,
                };
                let next = if is_second {
                    &split.second
                } else {
                    &split.first
                };
                next.corner(is_right, is_bottom)
            }
        }
    }
}

/// `trimEmptySplits` and `removeSplitWindow` — takes away the panes that are `gone`. What was beside one has
/// all the room then, and a window that has an anchor, or is the root, keeps that. False when nothing of
/// `node` is left.
fn prune(node: &mut Node, is_root: bool, gone: &dyn Fn(&Pane) -> bool) -> bool {
    let is_kept = is_root || node.anchor.is_some();
    let split = match &mut node.content {
        Content::Pane(pane) => return is_kept || !gone(pane),
        Content::Split(split) => split,
    };
    let first = prune(&mut split.first, false, gone);
    let second = prune(&mut split.second, false, gone);
    let (left, id) = match (first, second) {
        (true, true) => return true,
        (false, false) => (None, split.id),
        (true, false) => (Some(&mut split.first), split.id),
        (false, true) => (Some(&mut split.second), split.id),
    };
    let empty = Node::plain(Content::Pane(Pane::new(id)));
    let has_rest = left.is_some();
    let rest = left.map_or(empty.clone(), |left| mem::replace(&mut **left, empty));
    node.content = rest.content;
    node.anchor = node.anchor.take().or(rest.anchor);
    is_kept || has_rest
}

// ---- files ----

/// `EditorLayout` with its `SlotEntry`s, and `LayoutConfig` — a [`Dock`] in a file. A view is its name there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LayoutNode {
    /// `anchorId`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor_id: Option<String>,
    /// `vertical`.
    pub vertical: bool,
    /// `percentage`.
    pub percentage: f32,
    /// `first`. Without either of them it is a pane.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first: Option<Box<LayoutNode>>,
    /// `second`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub second: Option<Box<LayoutNode>>,
    /// `viewNames`, in the order of their tabs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<String>,
    /// `selectedViewName`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
}

impl LayoutNode {
    /// A pane with an anchor, and nothing in it.
    pub fn pane(anchor: &str) -> Self {
        Self {
            anchor_id: Some(anchor.to_owned()),
            ..Self::default()
        }
    }

    /// Two windows, of which the first has so much of the room.
    pub fn split(axis: Axis, percentage: f32, first: Self, second: Self) -> Self {
        Self {
            vertical: axis == Axis::Vertical,
            percentage,
            first: Some(Box::new(first)),
            second: Some(Box::new(second)),
            ..Self::default()
        }
    }

    /// What `new Editor()` splits its root into.
    pub fn editor() -> Self {
        let work = Self::split(Axis::Horizontal, 28.0, Self::pane(LEFT), Self::pane(CENTER));
        let left = Self::split(Axis::Vertical, 75.0, work, Self::pane(BOTTOM));
        Self::split(Axis::Horizontal, 80.0, left, Self::pane(RIGHT))
    }

    fn is_pane(&self) -> bool {
        self.first.is_none() && self.second.is_none()
    }

    fn axis(&self) -> Axis {
        if self.vertical {
            Axis::Vertical
        } else {
            Axis::Horizontal
        }
    }

    /// `FloatingLayout.viewNames` — every view in it.
    pub fn view_names(&self) -> Vec<&str> {
        let mut names: Vec<_> = self.views.iter().map(String::as_str).collect();
        for half in [&self.first, &self.second].into_iter().flatten() {
            names.extend(half.view_names());
        }
        names
    }
}

// ---- the tree ----

/// A window split into panes, see [the module](self).
#[derive(Clone, Debug, PartialEq)]
pub struct Dock {
    root: Node,
    maximized: Option<NodeId>,
    next: u32,
}

impl Default for Dock {
    /// `new SplittableWindow()` — one pane, and nothing in it.
    fn default() -> Self {
        Self {
            root: Node::plain(Content::Pane(Pane::new(NodeId(0)))),
            maximized: None,
            next: 1,
        }
    }
}

impl Dock {
    fn new_id(&mut self) -> NodeId {
        let id = NodeId(self.next);
        self.next += 1;
        id
    }

    // ---- looking ----

    /// `rootWindow`.
    pub fn root(&self) -> &Node {
        &self.root
    }

    /// `isSplit` of the root.
    pub fn is_split(&self) -> bool {
        matches!(self.root.content, Content::Split(_))
    }

    /// Every pane, the first first.
    pub fn panes(&self) -> Vec<&Pane> {
        self.root.panes()
    }

    /// `getAllViews`.
    pub fn views(&self) -> Vec<ViewId> {
        let panes = self.panes().into_iter();
        panes.flat_map(|pane| pane.views.iter().copied()).collect()
    }

    /// The opposite of `hasAnyView`.
    pub fn is_empty(&self) -> bool {
        self.panes().iter().all(|pane| pane.views.is_empty())
    }

    /// A pane.
    pub fn pane(&self, id: NodeId) -> Option<&Pane> {
        self.panes().into_iter().find(|pane| pane.id == id)
    }

    fn pane_mut(&mut self, id: NodeId) -> Option<&mut Pane> {
        match &mut self.root.find(id, 0)?.0.content {
            Content::Pane(pane) => Some(pane),
            Content::Split(_) => None,
        }
    }

    /// `view.getViewContainer()`.
    pub fn pane_of(&self, view: ViewId) -> Option<&Pane> {
        let mut panes = self.panes().into_iter();
        panes.find(|pane| pane.views.contains(&view))
    }

    /// The pane at a [`Place`].
    pub fn at(&self, place: &Place) -> NodeId {
        let window = self.root.anchored(&place.anchor).unwrap_or(&self.root);
        window.corner(place.is_right, place.is_bottom).id
    }

    /// `getMaximizedWindow` — the pane that has all the room, if one does. One that is empty does not, nor
    /// one that has it anyway.
    pub fn maximized(&self) -> Option<NodeId> {
        let id = self.maximized.filter(|_| self.is_split())?;
        let pane = self.pane(id)?;
        (!pane.views.is_empty()).then_some(id)
    }

    // ---- changing ----

    /// Forgets what does not hold any more.
    fn settle(&mut self) {
        self.maximized = self.maximized();
        if let Content::Pane(pane) = &mut self.root.content {
            pane.is_folded = false;
        }
    }

    /// `addView` and `addViewAt` — puts a view into a pane, from wherever it is. `index` is among the tabs
    /// as they are now, and `None` is after them. It is in front only when it is alone: see
    /// [`Self::select`]. False when there is no such pane.
    pub fn insert(&mut self, view: ViewId, pane: NodeId, index: Option<usize>) -> bool {
        let index = index.unwrap_or(usize::MAX);
        let Some(target) = self.pane_mut(pane) else {
            return false;
        };
        if let Some(place) = target.views.iter().position(|other| *other == view) {
            target.views.remove(place);
            let index = if place < index { index - 1 } else { index };
            target.views.insert(index.min(target.views.len()), view);
            return true;
        }
        self.remove(view);
        // Still there: a pane only goes when it is left, and its id goes where it goes.
        if let Some(target) = self.pane_mut(pane) {
            target.add(view, index);
        }
        true
    }

    /// `removeView` — takes a view out, and its pane when that was the last in it. False when it is not here.
    pub fn remove(&mut self, view: ViewId) -> bool {
        let Some(id) = self.pane_of(view).map(Pane::id) else {
            return false;
        };
        let is_left = self.pane_mut(id).is_some_and(|pane| {
            pane.take(view);
            pane.views.is_empty()
        });
        if is_left {
            prune(&mut self.root, true, &|pane| pane.id == id);
        }
        self.settle();
        true
    }

    /// `trimEmptySplits` — takes away every pane that is empty, but for those with an anchor.
    pub fn trim(&mut self) {
        prune(&mut self.root, true, &|pane| pane.views.is_empty());
        self.settle();
    }

    /// `splitNew` — a new pane at an edge of another, with `percentage` for whichever comes first. `None`
    /// when there is no such pane, or it is [`MAX_DEPTH`] deep already.
    pub fn open(&mut self, pane: NodeId, edge: Edge, percentage: f32) -> Option<NodeId> {
        let (split, added) = (self.new_id(), self.new_id());
        let (node, depth) = self.root.find(pane, 0)?;
        if depth >= MAX_DEPTH {
            return None;
        }
        let added_pane = Content::Pane(Pane::new(added));
        let old = mem::replace(&mut node.content, added_pane.clone());
        let halves = [old, added_pane].map(|content| Box::new(Node::plain(content)));
        let [old, added_node] = halves;
        let (first, second) = if edge.is_first() {
            (added_node, old)
        } else {
            (old, added_node)
        };
        node.content = Content::Split(Split {
            id: split,
            axis: edge.axis(),
            percentage: within_limits(percentage).unwrap_or(HALF),
            first,
            second,
        });
        Some(added)
    }

    /// `tryMoveToNewWindow` — puts a view into a pane of its own, at an edge of another. In one that is empty
    /// it has all of it. False when it is all there is in that pane, or there is no such pane.
    pub fn split(&mut self, view: ViewId, pane: NodeId, edge: Edge) -> bool {
        let Some(target) = self.pane(pane).filter(|pane| pane.views != [view]) else {
            return false;
        };
        let added = if target.views.is_empty() {
            None
        } else {
            self.open(pane, edge, HALF)
        };
        self.insert(view, added.unwrap_or(pane), None)
    }

    /// `selectView`. False when it is not here.
    pub fn select(&mut self, view: ViewId) -> bool {
        let id = self.pane_of(view).map(Pane::id);
        let pane = id.and_then(|id| self.pane_mut(id));
        pane.map(|pane| pane.select(view)).is_some()
    }

    /// `cycleFocusedView` — brings the tab to the front that is so many after the one that is. False with
    /// fewer than two.
    pub fn cycle(&mut self, pane: NodeId, offset: isize) -> bool {
        let pane = self.pane_mut(pane).filter(|pane| pane.views.len() > 1);
        let Some(pane) = pane else {
            return false;
        };
        let place = pane.views.iter().position(|view| {
            // Any there are, one is selected.
            Some(*view) == pane.selected()
        });
        let count = pane.views.len() as isize;
        let next = (place.unwrap_or(0) as isize + offset).rem_euclid(count);
        pane.select(pane.views[next as usize]);
        true
    }

    /// `toggleMaximize`. False when it has all the room anyway, or nothing to show.
    pub fn toggle_maximized(&mut self, pane: NodeId) -> bool {
        let before = self.maximized();
        self.maximized = Some(pane).filter(|pane| before != Some(*pane));
        self.settle();
        self.maximized != before
    }

    /// `restoreMaximized`.
    pub fn restore(&mut self) {
        self.maximized = None;
    }

    /// `collapse` and `expand`. False for the only pane there is.
    pub fn set_folded(&mut self, pane: NodeId, is_folded: bool) -> bool {
        if !self.is_split() {
            return false;
        }
        let pane = self.pane_mut(pane);
        pane.map(|pane| pane.is_folded = is_folded).is_some()
    }

    /// `setPercentage`, within [`LIMITS`]. False when there is no such split.
    pub fn set_percentage(&mut self, split: NodeId, percentage: f32) -> bool {
        let split = self.root.find_split(split);
        let Some((split, percentage)) = split.zip(within_limits(percentage)) else {
            return false;
        };
        split.percentage = percentage;
        true
    }

    // ---- files ----

    /// `captureLayout`. What has no name is left out.
    pub fn layout(&self, name: impl Fn(ViewId) -> Option<String>) -> LayoutNode {
        fn save(node: &Node, name: &dyn Fn(ViewId) -> Option<String>) -> LayoutNode {
            let blank = LayoutNode {
                anchor_id: node.anchor.clone(),
                percentage: HALF,
                ..LayoutNode::default()
            };
            match &node.content {
                Content::Pane(pane) => LayoutNode {
                    views: pane.views.iter().filter_map(|view| name(*view)).collect(),
                    selected: pane.selected().and_then(name),
                    ..blank
                },
                Content::Split(split) => LayoutNode {
                    anchor_id: node.anchor.clone(),
                    ..LayoutNode::split(
                        split.axis,
                        split.percentage,
                        save(&split.first, name),
                        save(&split.second, name),
                    )
                },
            }
        }
        save(&self.root, &name)
    }

    /// [`Self::load`] into a new one.
    pub fn from_layout(layout: &LayoutNode, take: impl FnMut(&str) -> Option<ViewId>) -> Self {
        let mut dock = Self::default();
        dock.load(layout, take);
        dock
    }

    /// `rebuildFromLayoutConfig`, and the views where they were — in place of all there is. `take` gives each
    /// view of a name once. Panes whose views are gone are still there, until [`Self::trim`].
    pub fn load(&mut self, layout: &LayoutNode, mut take: impl FnMut(&str) -> Option<ViewId>) {
        self.root = self.build(layout, 0, &mut take);
        settle_anchors(&mut self.root, &mut Vec::new(), &mut Vec::new());
        self.maximized = None;
    }

    fn build(
        &mut self,
        layout: &LayoutNode,
        depth: usize,
        take: &mut dyn FnMut(&str) -> Option<ViewId>,
    ) -> Node {
        let content = if layout.is_pane() || depth >= MAX_DEPTH {
            let mut pane = Pane::new(self.new_id());
            for name in layout.view_names() {
                let Some(view) = take(name) else {
                    continue;
                };
                pane.add(view, usize::MAX);
                if layout.selected.as_deref() == Some(name) {
                    pane.select(view);
                }
            }
            Content::Pane(pane)
        } else {
            let blank = LayoutNode::default();
            let id = self.new_id();
            let mut half = |half: &Option<Box<LayoutNode>>| {
                let half = half.as_deref().unwrap_or(&blank);
                Box::new(self.build(half, depth + 1, take))
            };
            Content::Split(Split {
                id,
                axis: layout.axis(),
                percentage: within_limits(layout.percentage).unwrap_or(HALF),
                first: half(&layout.first),
                second: half(&layout.second),
            })
        };
        Node {
            anchor: layout.anchor_id.clone(),
            content,
        }
    }

    /// `locateSavedSlot` — the pane a view of that name was in, for one that comes later than the layout did.
    /// When the pane is gone, for it was empty, and what was beside it is not, it is opened again. `None` when
    /// it was in none, or the window looks different now.
    pub fn seat(&mut self, saved: &LayoutNode, name: &str) -> Option<NodeId> {
        let holds = |half: &LayoutNode| half.view_names().contains(&name);
        let (mut node, mut saved) = (&self.root, saved);
        loop {
            if saved.is_pane() {
                return holds(saved).then(|| node.corner(false, false).id);
            }
            let halves = [(&saved.first, true), (&saved.second, false)].into_iter();
            let mut halves = halves.filter_map(|(half, first)| Some((half.as_deref()?, first)));
            let (half, is_first) = halves.find(|(half, _)| holds(half))?;
            match &node.content {
                Content::Split(split) if split.axis == saved.axis() => {
                    node = if is_first {
                        &split.first
                    } else {
                        &split.second
                    };
                    saved = half;
                }
                Content::Pane(pane) if pane.views.is_empty() => return Some(pane.id),
                Content::Pane(pane) if half.is_pane() => {
                    let edge = match (saved.axis(), is_first) {
                        (Axis::Vertical, true) => Edge::Top,
                        (Axis::Vertical, false) => Edge::Bottom,
                        (Axis::Horizontal, true) => Edge::Left,
                        (Axis::Horizontal, false) => Edge::Right,
                    };
                    let id = pane.id;
                    return self.open(id, edge, saved.percentage);
                }
                _ => return None,
            }
        }
    }
}

/// `createChildForConfig` — an anchor is one window's. When a layout gives it to several, it is that of the
/// last one, for Java moves it there, but never that of one in another. `around` are the anchors of the
/// windows `node` is in, and `after` those of the ones that come after it.
fn settle_anchors(node: &mut Node, around: &mut Vec<String>, after: &mut Vec<String>) {
    let taken = |anchor: &String| around.contains(anchor) || after.contains(anchor);
    if node.anchor.as_ref().is_some_and(taken) {
        node.anchor = None;
    }
    let own = node.anchor.clone();
    around.extend(own.clone());
    if let Content::Split(split) = &mut node.content {
        settle_anchors(&mut split.second, around, after);
        settle_anchors(&mut split.first, around, after);
    }
    if own.is_some() {
        around.pop();
    }
    after.extend(own);
}

/// `None` for what is no share at all. A saved zero is one of a window that was never laid out.
fn within_limits(percentage: f32) -> Option<f32> {
    let is_one = percentage.is_finite() && percentage != 0.0;
    is_one.then(|| percentage.clamp(LIMITS.0, LIMITS.1))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const A: ViewId = ViewId(0);
    const B: ViewId = ViewId(1);
    const C: ViewId = ViewId(2);
    const D: ViewId = ViewId(3);

    fn name(view: ViewId) -> Option<String> {
        Some(["a", "b", "c", "d"][view.0 as usize].to_owned())
    }

    fn by_name(name: &str) -> Option<ViewId> {
        let place = ["a", "b", "c", "d"].iter().position(|other| *other == name);
        place.map(|place| ViewId(place as u64))
    }

    /// `[a* b | c]` is a split from left to right, `/` one from top to bottom, and a `*` is in front.
    fn shape(node: &Node) -> String {
        let anchor = node.anchor().map_or(String::new(), |a| format!("{a}:"));
        let content = match &node.content {
            Content::Pane(pane) => {
                let tab = |view: &ViewId| {
                    let mark = if pane.selected() == Some(*view) {
                        "*"
                    } else {
                        ""
                    };
                    name(*view).unwrap() + mark
                };
                let tabs: Vec<_> = pane.views.iter().map(tab).collect();
                if tabs.is_empty() {
                    "-".to_owned()
                } else {
                    tabs.join(" ")
                }
            }
            Content::Split(split) => {
                let bar = if split.axis == Axis::Horizontal {
                    "|"
                } else {
                    "/"
                };
                format!("[{} {bar} {}]", shape(&split.first), shape(&split.second))
            }
        };
        anchor + &content
    }

    fn pane_of(dock: &Dock, view: ViewId) -> NodeId {
        dock.pane_of(view).unwrap().id
    }

    /// `[[a* | c*] / b* d]`.
    fn four() -> Dock {
        let mut dock = Dock::default();
        let root = dock.panes()[0].id;
        assert!(dock.insert(A, root, None));
        assert!(dock.split(B, root, Edge::Bottom));
        assert!(dock.split(C, pane_of(&dock, A), Edge::Right));
        assert!(dock.insert(D, pane_of(&dock, B), None));
        assert_eq!(shape(&dock.root), "[[a* | c*] / b* d]");
        dock
    }

    #[test]
    fn a_window_splits_at_each_edge_and_heals_when_a_pane_is_left() {
        for (edge, expected) in [
            (Edge::Left, "[b* | a*]"),
            (Edge::Right, "[a* | b*]"),
            (Edge::Top, "[b* / a*]"),
            (Edge::Bottom, "[a* / b*]"),
        ] {
            let mut dock = Dock::default();
            let root = dock.panes()[0].id;
            // An empty one is not split, and neither is one for the only view in it.
            assert!(dock.split(A, root, edge));
            assert!(!dock.split(A, root, edge));
            assert_eq!(shape(&dock.root), "a*");
            assert!(dock.split(B, root, edge));
            assert_eq!(shape(&dock.root), expected);
            assert!(dock.remove(B) && !dock.remove(B));
            assert_eq!(shape(&dock.root), "a*");
            assert!(dock.remove(A));
            assert!(dock.is_empty() && !dock.is_split());
        }
        let mut dock = four();
        let kept = pane_of(&dock, C);
        dock.remove(A);
        assert_eq!(shape(&dock.root), "[c* / b* d]");
        assert_eq!(pane_of(&dock, C), kept, "it moved, and is the same");
        assert!(!dock.insert(A, NodeId(99), None) && !dock.split(A, NodeId(99), Edge::Top));
    }

    #[test]
    fn a_pane_goes_when_its_last_view_is_dropped_elsewhere() {
        let mut dock = four();
        let below = pane_of(&dock, B);
        assert!(dock.insert(A, below, Some(1)));
        assert_eq!(shape(&dock.root), "[c* / b* a d]");
        // Out of the pane it is dropped at.
        assert!(dock.split(D, below, Edge::Left));
        assert_eq!(shape(&dock.root), "[c* / [d* | b* a]]");
    }

    #[test]
    fn an_index_counts_the_tabs_as_they_are() {
        let mut dock = Dock::default();
        let root = dock.panes()[0].id;
        for view in [A, B, C] {
            dock.insert(view, root, None);
        }
        for (view, index, expected) in [
            (A, Some(2), "b a* c"),
            (A, Some(1), "b a* c"),
            (A, Some(0), "a* b c"),
            (A, None, "b c a*"),
            (B, Some(2), "c b a*"),
            (D, Some(77), "c b a* d"),
        ] {
            assert!(dock.insert(view, root, index));
            assert_eq!(shape(&dock.root), expected, "{view:?} {index:?}");
        }
    }

    #[test]
    fn closing_a_tab_goes_back_to_the_one_before() {
        let mut dock = Dock::default();
        let root = dock.panes()[0].id;
        for view in [A, B, C, D] {
            dock.insert(view, root, None);
        }
        assert!(dock.select(C) && dock.select(D) && dock.select(B));
        dock.remove(B);
        assert_eq!(dock.panes()[0].selected(), Some(D));
        dock.remove(C);
        dock.remove(D);
        assert_eq!(dock.panes()[0].selected(), Some(A));
        assert!(!dock.select(D));

        for view in [B, C] {
            dock.insert(view, root, None);
        }
        let mut turn = |offset| {
            assert!(dock.cycle(root, offset));
            dock.panes()[0].selected().unwrap()
        };
        assert_eq!([turn(1), turn(1), turn(1), turn(-1)], [B, C, A, C]);
        dock.remove(B);
        dock.remove(C);
        assert!(!dock.cycle(root, 1), "there is one");
    }

    #[test]
    fn an_anchor_stays_when_its_pane_is_empty() {
        let mut dock = Dock::from_layout(&LayoutNode::editor(), |_| None);
        let empty = "[[[left:- | center:-] / bottom:-] | right:-]";
        assert_eq!(shape(&dock.root), empty);
        let center = dock.at(&Place::new(CENTER));
        dock.insert(A, center, None);
        dock.split(B, center, Edge::Right);
        dock.remove(A);
        // What was split off is in the anchored window now, and so is the next view.
        assert_eq!(dock.at(&Place::new(CENTER)), pane_of(&dock, B));
        dock.trim();
        assert_eq!(
            shape(&dock.root),
            "[[[left:- | center:b*] / bottom:-] | right:-]"
        );
        dock.remove(B);
        assert_eq!(shape(&dock.root), empty);
        // One that is not there is all of it.
        assert_eq!(dock.at(&Place::new("other")), dock.at(&Place::new(LEFT)));
        let corner = Place {
            is_right: true,
            ..Place::new("other")
        };
        assert_eq!(dock.at(&corner), dock.at(&Place::new(RIGHT)));
    }

    #[test]
    fn an_anchor_that_is_named_again_goes_to_the_last_that_is_not_in_another() {
        let pane = |anchor: &str| LayoutNode::pane(anchor);
        let split = |first, second| LayoutNode::split(Axis::Horizontal, 50.0, first, second);
        let within = LayoutNode {
            anchor_id: Some(LEFT.to_owned()),
            ..split(pane(LEFT), pane(CENTER))
        };
        for (layout, expected) in [
            (split(pane(RIGHT), pane(RIGHT)), "[- | right:-]"),
            (within.clone(), "left:[- | center:-]"),
            (split(within, pane(LEFT)), "[[- | center:-] | left:-]"),
        ] {
            assert_eq!(shape(&Dock::from_layout(&layout, |_| None).root), expected);
        }
    }

    #[test]
    fn each_corner_is_found() {
        let dock = four();
        let at = |is_right, is_bottom| {
            let place = Place {
                is_right,
                is_bottom,
                ..Place::new("")
            };
            dock.pane(dock.at(&place)).unwrap().views[0]
        };
        assert_eq!([at(false, false), at(true, false)], [A, C]);
        assert_eq!([at(false, true), at(true, true)], [B, B]);
    }

    #[test]
    fn an_edge_stays_within_its_limits() {
        let mut dock = four();
        let Content::Split(split) = &dock.root.content else {
            panic!("it is split");
        };
        let id = split.id;
        let share = |dock: &Dock| match &dock.root.content {
            Content::Split(split) => split.percentage,
            Content::Pane(_) => 0.0,
        };
        assert_eq!(share(&dock), 50.0);
        for (asked, expected) in [(30.0, 30.0), (-3.0, 5.0), (1e9, 95.0)] {
            assert!(dock.set_percentage(id, asked));
            assert_eq!(share(&dock), expected);
        }
        assert!(!dock.set_percentage(id, f32::NAN) && !dock.set_percentage(id, 0.0));
        assert!(!dock.set_percentage(pane_of(&dock, A), 50.0));
    }

    #[test]
    fn a_pane_has_all_the_room_until_there_is_nothing_in_it() {
        let mut dock = four();
        let (a, c) = (pane_of(&dock, A), pane_of(&dock, C));
        assert!(dock.toggle_maximized(a));
        assert_eq!(dock.maximized(), Some(a));
        dock.remove(B);
        assert_eq!(dock.maximized(), Some(a), "that is somewhere else");
        assert!(dock.toggle_maximized(c));
        assert!(dock.toggle_maximized(c));
        assert_eq!(dock.maximized(), None);
        dock.toggle_maximized(c);
        dock.remove(C);
        assert_eq!(dock.maximized(), None);
        dock.toggle_maximized(pane_of(&dock, D));
        dock.remove(A);
        assert_eq!(dock.maximized(), None, "it is the only one");
        dock.split(A, pane_of(&dock, D), Edge::Top);
        assert_eq!(dock.maximized(), None, "and does not come back to it");
        assert!(!dock.toggle_maximized(NodeId(99)));

        let mut alone = Dock::default();
        let root = alone.panes()[0].id;
        alone.insert(A, root, None);
        assert!(!alone.toggle_maximized(root) && !alone.set_folded(root, true));
    }

    #[test]
    fn a_folded_pane_unfolds_when_it_is_the_last() {
        let mut dock = four();
        dock.remove(B);
        dock.remove(D);
        assert_eq!(shape(&dock.root), "[a* | c*]");
        let c = pane_of(&dock, C);
        assert!(dock.set_folded(c, true));
        assert!(dock.pane(c).unwrap().is_folded());
        dock.remove(A);
        assert!(!dock.pane(c).unwrap().is_folded());
    }

    #[test]
    fn a_layout_is_the_same_out_of_a_file() {
        let mut dock = four();
        dock.select(D);
        let saved = dock.layout(name);
        assert_eq!(saved.view_names(), ["a", "c", "b", "d"]);
        let text = serde_json::to_string(&saved).unwrap();
        let read: LayoutNode = serde_json::from_str(&text).unwrap();
        assert_eq!(read, saved);
        let again = Dock::from_layout(&read, by_name);
        assert_eq!(shape(&again.root), "[[a* | c*] / b d*]");

        // Views that are gone leave empty panes, and those go.
        let mut fewer = Dock::from_layout(&read, |name| by_name(name).filter(|v| *v != C));
        assert_eq!(shape(&fewer.root), "[[a* | -] / b d*]");
        fewer.trim();
        assert_eq!(shape(&fewer.root), "[a* / b d*]");
        let mut none = Dock::from_layout(&read, |_| None);
        none.trim();
        assert_eq!(shape(&none.root), "-");
        assert_eq!(none.panes().len(), 1);
    }

    #[test]
    fn a_layout_somebody_broke_is_read_as_far_as_it_goes() {
        let half: LayoutNode =
            serde_json::from_value(json!({ "percentage": -4, "first": { "views": ["a"] } }))
                .unwrap();
        let mut dock = Dock::from_layout(&half, by_name);
        assert_eq!(shape(&dock.root), "[a* | -]");
        dock.trim();
        assert_eq!(shape(&dock.root), "a*");

        // Deeper than elements can be nested, nothing is lost.
        let mut deep = LayoutNode {
            views: vec!["a".to_owned()],
            ..LayoutNode::default()
        };
        for _ in 0..60 {
            deep = LayoutNode::split(Axis::Vertical, 0.0, deep, LayoutNode::default());
        }
        let mut dock = Dock::from_layout(&deep, by_name);
        assert_eq!((dock.views(), dock.panes().len()), (vec![A], MAX_DEPTH + 1));
        let pane = pane_of(&dock, A);
        assert_eq!(dock.open(pane, Edge::Top, 50.0), None);
        assert!(dock.split(B, pane, Edge::Top));
        assert_eq!(pane_of(&dock, B), pane, "it is a tab");
    }

    #[test]
    fn a_view_that_comes_later_finds_its_place() {
        // `[center:[a | b] / c]`, of which only `a` was there.
        let saved = LayoutNode::split(
            Axis::Vertical,
            70.0,
            LayoutNode {
                anchor_id: Some(CENTER.to_owned()),
                ..LayoutNode::split(
                    Axis::Horizontal,
                    30.0,
                    LayoutNode {
                        views: vec!["a".to_owned()],
                        ..LayoutNode::default()
                    },
                    LayoutNode {
                        views: vec!["b".to_owned()],
                        ..LayoutNode::default()
                    },
                )
            },
            LayoutNode {
                views: vec!["c".to_owned()],
                ..LayoutNode::pane(BOTTOM)
            },
        );
        let mut dock = Dock::from_layout(&saved, |name| by_name(name).filter(|v| *v == A));
        dock.trim();
        assert_eq!(shape(&dock.root), "[center:a* / bottom:-]");
        for (view, name) in [(C, "c"), (B, "b")] {
            let pane = dock.seat(&saved, name).unwrap();
            dock.insert(view, pane, None);
        }
        assert_eq!(shape(&dock.root), "[center:[a* | b*] / bottom:c*]");
        let Content::Split(split) = &dock.root.content else {
            panic!("it is split");
        };
        let Content::Split(inner) = &split.first.content else {
            panic!("it is split");
        };
        assert_eq!(inner.percentage, 30.0);
        assert_eq!(dock.seat(&saved, "nobody"), None);

        // Into the first pane there is, when none of them came.
        let mut empty = Dock::from_layout(&saved, |_| None);
        empty.trim();
        assert_eq!(shape(&empty.root), "[center:- / bottom:-]");
        let pane = empty.seat(&saved, "b").unwrap();
        empty.insert(B, pane, None);
        assert_eq!(shape(&empty.root), "[center:b* / bottom:-]");

        // A window that was split the other way since has no such place.
        let mut other = Dock::default();
        let root = other.panes()[0].id;
        other.insert(C, root, None);
        other.split(D, root, Edge::Left);
        assert_eq!(other.seat(&saved, "a"), None);
    }
}
