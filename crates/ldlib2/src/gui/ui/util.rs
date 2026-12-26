//! `gui.util` — trees to put in a list or a menu, windows dragged by their edges, and a few rules about
//! where to draw.
//!
//! # What became of the thirteen classes
//!
//! | Java | Rust |
//! |---|---|
//! | `ITreeNode`, `TreeNode` | [`ITreeNode`], [`TreeNode`] |
//! | `TreeBuilder`, `TreeBuilder.Menu` | [`TreeBuilder`], [`MenuBuilder`] |
//! | `FileNode` | [`FileNode`], over [`AssetFiles`] |
//! | `WindowDragHelper` | [`WindowDragHelper`], all but `drawResizeIcon` |
//! | `ClampedTooltipPositioner` | [`ClampedTooltipPositioner`], with the vanilla placement it corrects |
//! | `DrawerHelper` | [`DrawerHelper`], the two methods that decide anything |
//! | `TextFormattingUtil` | [`TextFormattingUtil`] |
//! | `UISoundUtils` | [`UISound`], for the game to play |
//! | `PerTickIntCounter` | [`PerTickIntCounter`], given the time and not the world |
//! | `ITickable` | gone: a listener for [`EventKind::Tick`] |
//! | `ClickData` | gone: [`UIEvent::button`] and [`UIEvent::modifiers`]. Nothing used it |
//! | `Eyedropper` | gone: the whole file is commented out |
//!
//! # Gestures without a renderer
//!
//! A drag is arithmetic on the pointer and the box it started with, so [`WindowDragHelper`] survives
//! whole. What it takes to draw one is data: the icon is a [`Texture`], in the [`Drag`]. An eyedropper
//! is the opposite. It is a read of the screen's pixels and nothing else, and so there would be nothing
//! to port even if the Java had not given up on it.
//!
//! `DrawerHelper` hands vertices to Minecraft. Two of its methods work something out first, how four
//! bars make a border and how a 16 pixel sprite fills a tank from the bottom, and those are here. The
//! rest is the renderer's.
//!
//! # Trees
//!
//! Nodes are handles, as elements are, and hold their parent weakly. [`FileNode`] is the tree over
//! asset paths: [`AssetFiles`] says what is in a folder and where it is read from, and the node adds
//! what a list wants to know that asks twenty times a second. `TreeNode.setValid` was never called, and
//! is not here.
//!
//! # Deviations
//!
//! - Two [`TreeNode`]s are equal when their keys are, from the root down. Java compares the key, the
//!   depth and the content, so the same entry in two submenus is one, and an entry with a new
//!   `Runnable` is another.
//! - Files are in order whatever their case. Java has the order of the system, which on Windows is that
//!   and on Linux has every capital first.
//! - [`TreeBuilder::end_branch`] at the root does nothing. Java takes the root away and fails later.
//! - `formatLongToCompactString(500, 2)` failed for want of a suffix. It is `500`.
//! - `formatLongToCompactStringBuckets(1500, 4)` is `1500m`. In Java it is `1500`, which reads as that
//!   many whole buckets.
//! - The callback for the end of a move is not called for the end of a resize of the same element, nor
//!   the other way round.

use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt::{self, Debug};
use std::fs;
use std::hash::{Hash, Hasher};
use std::iter::successors;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant, SystemTime};

use glam::Vec2;

use super::style::values::Texture;
use super::widget::{Drag, EventKind, UIElement, UIEvent};
use crate::math::{Position, Size};
use crate::utils::assets::AssetFiles;
use crate::utils::clock;

// ---- trees ----

/// `ITreeNode` — something a tree list can show. An implementation is a handle: a clone is the same
/// node, and two are equal when they stand for the same thing, even in trees made one after another.
pub trait ITreeNode: Clone + PartialEq {
    /// What a node is found by among its siblings.
    type Key;
    /// What it stands for, where that is more than its key.
    type Content;

    /// `getKey`.
    fn key(&self) -> &Self::Key;

    /// `getContent`.
    fn content(&self) -> Option<Self::Content> {
        None
    }

    /// `getParent`. Parents are held weakly, so whoever has the tree holds its root.
    fn parent(&self) -> Option<Self>;

    /// `getChildren`. A list asks on every tick, to follow a tree that changes.
    fn children(&self) -> Vec<Self>;

    /// `isLeaf`, and the opposite of `isBranch`.
    fn is_leaf(&self) -> bool {
        self.children().is_empty()
    }

    /// `getDimension` — how many nodes it is in. The root is in none.
    fn depth(&self) -> usize {
        successors(self.parent(), Self::parent).count()
    }

    /// `getSiblingIndex`.
    fn sibling_index(&self) -> Option<usize> {
        let siblings = self.parent()?.children();
        siblings.iter().position(|sibling| sibling == self)
    }

    /// `flatten` — this node and everything in it, each before what is in it.
    fn flatten(&self) -> Vec<Self> {
        let mut found = vec![self.clone()];
        for child in self.children() {
            found.extend(child.flatten());
        }
        found
    }
}

struct TreeState<K, V> {
    key: K,
    content: RefCell<Option<V>>,
    parent: Weak<TreeState<K, V>>,
    children: RefCell<Vec<TreeNode<K, V>>>,
}

/// `TreeNode` — a node of a tree held in memory.
pub struct TreeNode<K, V>(Rc<TreeState<K, V>>);

impl<K, V> Clone for TreeNode<K, V> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<K: PartialEq, V> PartialEq for TreeNode<K, V> {
    /// `equals` — the same keys, from the root down.
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || self.0.key == other.0.key && self.above() == other.above()
    }
}

impl<K: Eq, V> Eq for TreeNode<K, V> {}

impl<K: Hash, V> Hash for TreeNode<K, V> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.key.hash(state);
    }
}

impl<K: Debug, V> Debug for TreeNode<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.key.fmt(f)?;
        let children = self.0.children.borrow();
        if children.is_empty() {
            return Ok(());
        }
        f.debug_list().entries(children.iter()).finish()
    }
}

impl<K, V> TreeNode<K, V> {
    /// `new TreeNode(key)` — a root.
    pub fn new(key: K) -> Self {
        Self::under(Weak::new(), key)
    }

    fn under(parent: Weak<TreeState<K, V>>, key: K) -> Self {
        Self(Rc::new(TreeState {
            key,
            content: RefCell::new(None),
            parent,
            children: RefCell::default(),
        }))
    }

    fn above(&self) -> Option<Self> {
        self.0.parent.upgrade().map(Self)
    }

    /// `content = …`.
    pub fn set_content(&self, content: V) {
        self.0.content.replace(Some(content));
    }

    /// `createChild` — another one, even if there is one with that key.
    pub fn create_child(&self, key: K) -> Self {
        let child = Self::under(Rc::downgrade(&self.0), key);
        self.0.children.borrow_mut().push(child.clone());
        child
    }

    fn find_child(&self, is_it: impl Fn(&Self) -> bool) -> Option<Self> {
        let children = self.0.children.borrow();
        children.iter().find(|child| is_it(child)).cloned()
    }

    fn has_children(&self) -> bool {
        !self.0.children.borrow().is_empty()
    }

    /// `removeChild` — the first that `is_it`. False when none is.
    fn remove_first(&self, is_it: impl Fn(&Self) -> bool) -> bool {
        let place = self.0.children.borrow().iter().position(is_it);
        // Dropped after the borrow, for its content may do anything when it goes.
        let removed = place.map(|place| self.0.children.borrow_mut().remove(place));
        removed.is_some()
    }
}

impl<K: PartialEq, V> TreeNode<K, V> {
    /// `getChild` — the first with that key.
    pub fn child(&self, key: &K) -> Option<Self> {
        self.find_child(|child| child.0.key == *key)
    }

    /// `getOrCreateChild`.
    pub fn get_or_create_child(&self, key: K) -> Self {
        self.child(&key).unwrap_or_else(|| self.create_child(key))
    }

    /// `removeChild` — the first with that key. False when there is none.
    pub fn remove_child(&self, key: &K) -> bool {
        self.remove_first(|child| child.0.key == *key)
    }
}

impl<K: PartialEq, V: Clone> ITreeNode for TreeNode<K, V> {
    type Key = K;
    type Content = V;

    fn key(&self) -> &K {
        &self.0.key
    }

    fn content(&self) -> Option<V> {
        self.0.content.borrow().clone()
    }

    fn parent(&self) -> Option<Self> {
        self.above()
    }

    fn children(&self) -> Vec<Self> {
        self.0.children.borrow().clone()
    }
}

/// `TreeBuilder` — puts a tree together from the top, one branch at a time.
pub struct TreeBuilder<K, V> {
    root: TreeNode<K, V>,
    /// `stack`, without the root.
    open: Vec<TreeNode<K, V>>,
}

impl<K: PartialEq, V> TreeBuilder<K, V> {
    /// `TreeBuilder.start`.
    pub fn new(key: K) -> Self {
        Self {
            root: TreeNode::new(key),
            open: Vec::new(),
        }
    }

    /// `peek` — the branch being built.
    pub fn current(&self) -> &TreeNode<K, V> {
        self.open.last().unwrap_or(&self.root)
    }

    /// `branch` — builds a branch of that key: the one there is, or else a new one, which a leaf of the
    /// same key turns into.
    pub fn branch(&mut self, key: K, build: impl FnOnce(&mut Self)) -> &mut Self {
        self.dive_branch([key], build)
    }

    /// `diveBranch` — the same for a branch in a branch, and so on.
    pub fn dive_branch(
        &mut self,
        keys: impl IntoIterator<Item = K>,
        build: impl FnOnce(&mut Self),
    ) -> &mut Self {
        let depth = self.open.len();
        for key in keys {
            let is_it = |child: &TreeNode<K, V>| child.has_children() && child.0.key == key;
            match self.current().find_child(is_it) {
                Some(branch) => self.open.push(branch),
                None => {
                    self.start_branch(key);
                }
            }
        }
        build(self);
        self.open.truncate(depth);
        self
    }

    /// `startBranch` — what follows goes into the child with that key, until [`Self::end_branch`].
    pub fn start_branch(&mut self, key: K) -> &mut Self {
        self.open.push(self.current().get_or_create_child(key));
        self
    }

    /// `endBranch`.
    pub fn end_branch(&mut self) -> &mut Self {
        self.open.pop();
        self
    }

    /// `content` — of the branch itself.
    pub fn content(&mut self, content: V) -> &mut Self {
        self.current().set_content(content);
        self
    }

    /// `leaf`.
    pub fn leaf(&mut self, key: K, content: V) -> &mut Self {
        self.current().get_or_create_child(key).set_content(content);
        self
    }

    /// `remove`.
    pub fn remove(&mut self, key: &K) -> &mut Self {
        self.current().remove_child(key);
        self
    }

    /// `isEmpty` — whether nothing is in the branch being built.
    pub fn is_empty(&self) -> bool {
        !self.current().has_children()
    }

    /// `build` — the whole tree, whatever branch is open.
    pub fn build(self) -> TreeNode<K, V> {
        self.root
    }
}

/// `Tuple<IGuiTexture, Component>` and `CROSS_LINE` — what a menu shows.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuKey {
    /// An entry. One without an icon is `"name".into()`.
    Entry {
        /// `getIcon`.
        icon: Texture,
        /// `getName`, a translation key.
        name: String,
    },
    /// `CROSS_LINE` — a line between two groups of entries.
    CrossLine,
}

impl MenuKey {
    fn name(&self) -> Option<&str> {
        match self {
            Self::Entry { name, .. } => Some(name),
            Self::CrossLine => None,
        }
    }
}

impl From<&str> for MenuKey {
    fn from(name: &str) -> Self {
        (Texture::default(), name).into()
    }
}

impl From<(Texture, &str)> for MenuKey {
    fn from((icon, name): (Texture, &str)) -> Self {
        let name = name.to_owned();
        Self::Entry { icon, name }
    }
}

/// The `Runnable` of a menu entry.
#[derive(Clone)]
pub enum MenuAction {
    /// Runs when it is picked.
    Run(Rc<dyn Fn()>),
    /// `DISABLED` — shown, and cannot be picked. For an action that exists and is not available here.
    Disabled,
}

/// What a [`MenuBuilder`] makes.
pub type MenuNode = TreeNode<MenuKey, MenuAction>;

/// `TreeBuilder.Menu` — a [`TreeBuilder`] for menus.
///
/// `uiProvider`, which makes the row of an entry, has a `Label` in it and belongs with the menu itself.
pub struct MenuBuilder(TreeBuilder<MenuKey, MenuAction>);

impl Default for MenuBuilder {
    /// `TreeBuilder.Menu.start`.
    fn default() -> Self {
        Self(TreeBuilder::new("".into()))
    }
}

impl MenuBuilder {
    /// `crossLine` — a line, unless that would be the first thing in the menu or right after another.
    /// One that ends up last is taken away again.
    pub fn cross_line(&mut self) -> &mut Self {
        let current = self.0.current();
        let last = current.0.children.borrow().last().cloned();
        if last.is_some_and(|last| last.0.key != MenuKey::CrossLine) {
            current.create_child(MenuKey::CrossLine);
        }
        self
    }

    /// `branch` — a menu in the menu. Without an icon it goes on with the one of that name, whatever
    /// icon that has.
    pub fn branch(&mut self, key: impl Into<MenuKey>, build: impl FnOnce(&mut Self)) -> &mut Self {
        let key = key.into();
        let has_icon = matches!(&key, MenuKey::Entry { icon, .. } if *icon != Texture::default());
        let is_it = |child: &MenuNode| {
            !has_icon && child.has_children() && child.0.key.name() == key.name()
        };
        let current = self.0.current();
        let branch = current.find_child(is_it);
        let branch = branch.unwrap_or_else(|| current.get_or_create_child(key));
        let depth = self.0.open.len();
        self.0.open.push(branch.clone());
        build(self);
        self.0.open.truncate(depth);
        strip_line(&branch);
        self
    }

    /// `leaf` — an entry that runs `action`.
    pub fn leaf(&mut self, key: impl Into<MenuKey>, action: impl Fn() + 'static) -> &mut Self {
        self.0.leaf(key.into(), MenuAction::Run(Rc::new(action)));
        self
    }

    /// `disabledLeaf`.
    pub fn disabled_leaf(&mut self, key: impl Into<MenuKey>) -> &mut Self {
        self.0.leaf(key.into(), MenuAction::Disabled);
        self
    }

    /// `remove` — the first entry of that name, whatever its icon.
    pub fn remove(&mut self, name: &str) -> &mut Self {
        let is_it = |child: &MenuNode| child.0.key.name() == Some(name);
        self.0.current().remove_first(is_it);
        self
    }

    /// `isEmpty`.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `build`.
    pub fn build(self) -> MenuNode {
        let root = self.0.build();
        strip_line(&root);
        root
    }

    /// `handle` — runs what an entry does. False when that is nothing: for a branch, and one that is
    /// disabled.
    pub fn handle(node: &MenuNode) -> bool {
        match node.content() {
            Some(MenuAction::Run(action)) if node.is_leaf() => {
                action();
                true
            }
            _ => false,
        }
    }
}

/// Takes away a line with nothing after it.
fn strip_line(menu: &MenuNode) {
    let mut children = menu.0.children.borrow_mut();
    children.pop_if(|last| last.0.key == MenuKey::CrossLine);
}

/// `MAX_CACHE_AGE_NS` — how long a listing is good for when the folder does not say that it changed.
/// Its time stamp comes from a clock that on Windows moves every 15 ms or so, and misses what happens
/// between.
const MAX_LISTING_AGE: Duration = Duration::from_millis(250);

/// `FileNode.valid` — which files a tree shows.
pub type FileFilter = Rc<dyn Fn(&FileNode) -> bool>;

/// `childrenCache`, `cacheStamp` and `cacheTime`.
struct Listing {
    children: Vec<FileNode>,
    stamp: Option<SystemTime>,
    at: Instant,
}

struct FileState {
    path: PathBuf,
    parent: Weak<FileState>,
    is_dir: bool,
    is_file: bool,
    is_packed: bool,
    files: Rc<AssetFiles>,
    filter: RefCell<Option<FileFilter>>,
    /// `folders` — what is in it, when that is not up to the disk.
    folders: Option<Vec<PathBuf>>,
    listing: RefCell<Option<Listing>>,
}

/// `FileNode` — a file or a folder, and what is in it as of now. A clone is the same node.
///
/// What a folder holds is up to [`AssetFiles::list`], so in a namespace's folder it is the namespace's
/// own files and those of the mods and resource packs under them.
///
/// A list asks for the children on every tick, so they are kept. They are read again when the folder's
/// time stamp moved, which it does for an entry that is added, removed or renamed and not for one that
/// is written to, and otherwise four times a second.
#[derive(Clone)]
pub struct FileNode(Rc<FileState>);

impl PartialEq for FileNode {
    /// `equals` — the same path at the same depth, even from another listing.
    fn eq(&self, other: &Self) -> bool {
        self.0.path == other.0.path && self.depth() == other.depth()
    }
}

impl Eq for FileNode {}

impl Hash for FileNode {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.path.hash(state);
    }
}

impl Debug for FileNode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.path.fmt(f)
    }
}

impl FileNode {
    /// `new FileNode(path)` — a root. When the mounts or packs change, make a new one.
    pub fn new(path: impl Into<PathBuf>, files: Rc<AssetFiles>) -> Self {
        Self::at(path.into(), files, Weak::new(), None)
    }

    /// `FileNode.ofFolders` — a node with these folders in it, for a tree that shows several side by
    /// side. `name` only names it. A folder that is gone later stays.
    pub fn of_folders(
        name: impl Into<PathBuf>,
        folders: Vec<PathBuf>,
        files: Rc<AssetFiles>,
    ) -> Self {
        Self(Rc::new(FileState {
            path: name.into(),
            parent: Weak::new(),
            is_dir: true,
            is_file: false,
            is_packed: false,
            files,
            filter: RefCell::default(),
            folders: Some(folders),
            listing: RefCell::default(),
        }))
    }

    /// A node that was in no listing, and has to ask what it is.
    fn at(
        path: PathBuf,
        files: Rc<AssetFiles>,
        parent: Weak<FileState>,
        filter: Option<FileFilter>,
    ) -> Self {
        let place = files.locate(&path);
        Self(Rc::new(FileState {
            is_dir: place.as_ref().is_some_and(|place| place.is_dir()),
            is_file: place.as_ref().is_some_and(|place| place.is_file()),
            is_packed: files.is_packed(&path),
            path,
            parent,
            files,
            filter: RefCell::new(filter),
            folders: None,
            listing: RefCell::default(),
        }))
    }

    /// `setValid` — shows only what `filter` is true for, at every level from here.
    pub fn set_filter(&self, filter: impl Fn(&FileNode) -> bool + 'static) {
        self.0.filter.replace(Some(Rc::new(filter)));
        self.invalidate();
    }

    /// `toString` — the name in the folder it is in.
    pub fn name(&self) -> Cow<'_, str> {
        let name = self.0.path.file_name();
        name.unwrap_or(self.0.path.as_os_str()).to_string_lossy()
    }

    /// `isDirectory`, as of when it was listed.
    pub fn is_dir(&self) -> bool {
        self.0.is_dir
    }

    /// `isFile`, as of when it was listed.
    pub fn is_file(&self) -> bool {
        self.0.is_file
    }

    /// `isPacked` — whether it comes from a mod or a resource pack, and cannot be written to.
    pub fn is_packed(&self) -> bool {
        self.0.is_packed
    }

    /// `holdsFolders` — whether it is one of [`Self::of_folders`].
    pub fn holds_folders(&self) -> bool {
        self.0.folders.is_some()
    }

    /// `invalidate` — reads the folder again the next time, whatever its time stamp.
    pub fn invalidate(&self) {
        self.0.listing.take();
    }

    /// [`ITreeNode::children`] at the time `now`.
    fn children_at(&self, now: Instant) -> Vec<Self> {
        let is_given = self.holds_folders();
        // Before it is read: what changes meanwhile leaves a stamp that does not match.
        let stamp =
            (!is_given).then(|| fs::metadata(&self.0.path).and_then(|data| data.modified()));
        let stamp = stamp.and_then(Result::ok);
        if let Some(listing) = &*self.0.listing.borrow()
            && (is_given
                || listing.stamp == stamp
                    && now.saturating_duration_since(listing.at) < MAX_LISTING_AGE)
        {
            return listing.children.clone();
        }
        let filter = self.0.filter.borrow().clone();
        let is_shown = |node: &Self| filter.as_ref().is_none_or(|filter| filter(node));
        let parent = Rc::downgrade(&self.0);
        let children: Vec<_> = match &self.0.folders {
            Some(folders) => {
                let nodes = folders.iter().map(|folder| {
                    let files = Rc::clone(&self.0.files);
                    Self::at(folder.clone(), files, parent.clone(), filter.clone())
                });
                nodes.filter(is_shown).collect()
            }
            None => {
                let nodes = self.0.files.list(&self.0.path).into_iter().map(|listed| {
                    Self(Rc::new(FileState {
                        path: listed.entry.path,
                        parent: parent.clone(),
                        is_dir: listed.entry.is_dir,
                        is_file: listed.entry.is_file,
                        is_packed: listed.packed,
                        files: Rc::clone(&self.0.files),
                        filter: RefCell::new(filter.clone()),
                        folders: None,
                        listing: RefCell::default(),
                    }))
                });
                let mut nodes: Vec<_> = nodes.filter(is_shown).collect();
                // Folders first. Two names that differ in case are in the order of their bytes.
                nodes.sort_by_cached_key(|node| {
                    let name = node.name().into_owned();
                    (!node.is_dir(), name.to_lowercase(), name)
                });
                nodes
            }
        };
        self.0.listing.replace(Some(Listing {
            children: children.clone(),
            stamp,
            at: now,
        }));
        children
    }
}

impl ITreeNode for FileNode {
    type Key = PathBuf;
    type Content = ();

    fn key(&self) -> &PathBuf {
        &self.0.path
    }

    fn parent(&self) -> Option<Self> {
        self.0.parent.upgrade().map(Self)
    }

    fn children(&self) -> Vec<Self> {
        self.children_at(clock::now())
    }

    /// A file is one and a folder is not, so an empty folder still shows as something to open.
    fn is_leaf(&self) -> bool {
        self.is_file()
    }
}

// ---- windows ----

/// `WindowDragHelper.ResizeHandle` — an edge or a corner of a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeHandle {
    /// `TOP_LEFT`.
    TopLeft,
    /// `TOP_RIGHT`.
    TopRight,
    /// `BOTTOM_LEFT`.
    BottomLeft,
    /// `BOTTOM_RIGHT`.
    BottomRight,
    /// `LEFT`.
    Left,
    /// `RIGHT`.
    Right,
    /// `TOP`.
    Top,
    /// `BOTTOM`.
    Bottom,
}

impl ResizeHandle {
    /// `EnumSet.allOf(ResizeHandle.class)`. The corners first, for they are on two edges.
    pub const ALL: [Self; 8] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
        Self::Left,
        Self::Right,
        Self::Top,
        Self::Bottom,
    ];

    /// Along each axis, whether it moves the start, -1, the end, 1, or neither.
    fn sides(self) -> (i8, i8) {
        match self {
            Self::TopLeft => (-1, -1),
            Self::TopRight => (1, -1),
            Self::BottomLeft => (-1, 1),
            Self::BottomRight => (1, 1),
            Self::Left => (-1, 0),
            Self::Right => (1, 0),
            Self::Top => (0, -1),
            Self::Bottom => (0, 1),
        }
    }

    /// `icon` — two arrows along the way it goes, and their size.
    pub fn icon(self) -> (Texture, Vec2) {
        let (region, turn, size) = match self {
            Self::Top | Self::Bottom => ("219, 233, 7, 11", "", Vec2::new(7.0, 11.0)),
            Self::Left | Self::Right => ("214, 191, 13, 7", "", Vec2::new(13.0, 7.0)),
            Self::TopLeft | Self::BottomRight => {
                ("214, 191, 13, 7", " rotate(45)", Vec2::new(13.0, 7.0))
            }
            Self::TopRight | Self::BottomLeft => {
                ("214, 191, 13, 7", " rotate(-45)", Vec2::new(13.0, 7.0))
            }
        };
        let sprite = format!("sprite(ldlib2:textures/gui/icon/gdp_icons.png, {region}){turn}");
        (Texture::parse(&sprite).unwrap_or_default(), size)
    }
}

/// `WindowDragHelper.DragMove` — a window on the move, and where in its parent it was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragMove(pub Vec2);

/// `WindowDragHelper.DragResize` — a window being resized, and the box it had.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragResize {
    /// `startX` and `startY`, in its parent.
    pub start: Vec2,
    /// `startW` and `startH`.
    pub size: Vec2,
    /// `handle`.
    pub handle: ResizeHandle,
}

/// What `setBorderResize` takes besides the elements and its callbacks.
#[derive(Clone, Debug, PartialEq)]
pub struct BorderResize {
    /// `border` — how far in from its edge a window can be grabbed.
    pub border: f32,
    /// `minSize`.
    pub min_size: Vec2,
    /// `maxSize`.
    pub max_size: Vec2,
    /// `allowedHandles`.
    pub handles: Vec<ResizeHandle>,
}

/// `WindowDragHelper`.
pub struct WindowDragHelper;

impl WindowDragHelper {
    /// `setDragMove` — dragging `element`, a title bar, moves `target`, its window. `can_start` sees the
    /// press, and `on_end` the end of the drag.
    ///
    /// The window follows the pointer wherever it goes, off the screen too. To bring it back, call
    /// [`UIElement::adapt_position_to_screen`] in `on_end`.
    pub fn set_drag_move(
        element: &UIElement,
        target: &UIElement,
        can_start: impl Fn(&UIEvent) -> bool + 'static,
        on_end: impl Fn(&mut UIEvent) + 'static,
    ) {
        let window = target.downgrade();
        element.on(EventKind::MouseDown, move |event| {
            let Some(target) = window.upgrade().filter(|_| can_start(event)) else {
                return;
            };
            let icon = Texture::parse("icon(move)").unwrap_or_default();
            let drag = Drag::new(DragMove(target.location()), icon).sized(Vec2::splat(12.0));
            event.current.start_drag(drag);
            event.stop_propagation();
        });
        let window = target.downgrade();
        element.on(EventKind::DragSourceUpdate, move |event| {
            let drag = event.drag.as_ref().and_then(Drag::object::<DragMove>);
            let (Some(DragMove(start)), Some(target)) = (drag, window.upgrade()) else {
                return;
            };
            let moved = event
                .current
                .to_local_distance(event.position - event.drag_start);
            let to = *start + moved;
            target.layout().left(to.x).top(to.y);
        });
        element.on(EventKind::DragEnd, move |event| {
            if event
                .drag
                .as_ref()
                .and_then(Drag::object::<DragMove>)
                .is_some()
            {
                on_end(event);
            }
        });
    }

    /// `setBorderResize` — dragging an edge of `element` resizes `target`. `can_start` sees the press,
    /// `can_go_on` every step, which it may refuse, and `on_end` the end of the drag.
    pub fn set_border_resize(
        element: &UIElement,
        target: &UIElement,
        limits: BorderResize,
        can_start: impl Fn(&UIEvent) -> bool + 'static,
        can_go_on: impl Fn(&UIEvent, &DragResize) -> bool + 'static,
        on_end: impl Fn(&mut UIEvent) + 'static,
    ) {
        let (
            window,
            BorderResize {
                border, handles, ..
            },
        ) = (target.downgrade(), limits.clone());
        element.on(EventKind::MouseDown, move |event| {
            let Some(target) = window.upgrade().filter(|_| can_start(event)) else {
                return;
            };
            let source = event.current.clone();
            let handle = Self::detect_resize_handle(&source, event.position, border, &handles);
            if let Some(handle) = handle {
                let (icon, size) = handle.icon();
                let resize = DragResize {
                    start: target.location(),
                    size: target.size(),
                    handle,
                };
                source.start_drag(Drag::new(resize, icon).sized(size));
                event.stop_propagation();
            }
        });
        let window = target.downgrade();
        element.on(EventKind::DragSourceUpdate, move |event| {
            let resize = event.drag.as_ref().and_then(Drag::object::<DragResize>);
            let (Some(resize), Some(target)) = (resize, window.upgrade()) else {
                return;
            };
            if !can_go_on(event, resize) {
                return;
            }
            let moved = event
                .current
                .to_local_distance(event.position - event.drag_start);
            let (start, size) =
                Self::compute_resize_rect(resize, moved, limits.min_size, limits.max_size);
            let layout = target.layout();
            layout.left(start.x).top(start.y);
            layout.width(size.x).height(size.y);
        });
        element.on(EventKind::DragEnd, move |event| {
            let is_resize = event.drag.as_ref().and_then(Drag::object::<DragResize>);
            if is_resize.is_some() {
                on_end(event);
            }
        });
    }

    /// `computeResizeRect` — position and size after the pointer moved that far. The size stays between
    /// `min` and `max`, and the edges that are not dragged stay where they are.
    pub fn compute_resize_rect(
        drag: &DragResize,
        moved: Vec2,
        min: Vec2,
        max: Vec2,
    ) -> (Vec2, Vec2) {
        let axis = |side: i8, start: f32, size: f32, moved: f32, min: f32, max: f32| {
            if side == 0 {
                return (start, size);
            }
            // Not `clamp`, which panics when the limits are the wrong way round.
            let resized = (size + f32::from(side) * moved).max(min).min(max);
            let is_start = side < 0;
            (
                if is_start {
                    start + size - resized
                } else {
                    start
                },
                resized,
            )
        };
        let (x, y) = drag.handle.sides();
        let (left, width) = axis(x, drag.start.x, drag.size.x, moved.x, min.x, max.x);
        let (top, height) = axis(y, drag.start.y, drag.size.y, moved.y, min.y, max.y);
        (Vec2::new(left, top), Vec2::new(width, height))
    }

    /// `detectResizeHandle` — which of `handles` is at `point` of the UI, within `border` of an edge of
    /// `element`. For the icon to show at the pointer, [`ResizeHandle::icon`].
    pub fn detect_resize_handle(
        element: &UIElement,
        point: Vec2,
        border: f32,
        handles: &[ResizeHandle],
    ) -> Option<ResizeHandle> {
        let at = element.to_local(point) - element.position();
        let is_at = |side: i8, at: f32, size: f32| match side {
            -1 => (0.0..=border).contains(&at),
            1 => (size - border..=size).contains(&at),
            _ => true,
        };
        ResizeHandle::ALL.into_iter().find(|handle| {
            let ((x, y), size) = (handle.sides(), element.size());
            handles.contains(handle) && is_at(x, at.x, size.x) && is_at(y, at.y, size.y)
        })
    }
}

// ---- where to draw ----

/// `ClampedTooltipPositioner` — where a tooltip goes.
pub struct ClampedTooltipPositioner;

impl ClampedTooltipPositioner {
    /// `MARGIN` — how near the edge of the screen a tooltip gets.
    const MARGIN: i32 = 4;
    /// `CURSOR_GAP` — how far from the pointer it is.
    const CURSOR_GAP: i32 = 12;

    /// `positionTooltip` — up and to the right of the pointer, to the left of it where the right has no
    /// room, and below it where the top has none. Where nothing helps, it covers the pointer and starts
    /// on the screen.
    ///
    /// The pointer may be anywhere. Minecraft has one at `i32::MAX` for none.
    pub fn position_tooltip(screen: Size, pointer: Position, tooltip: Size) -> Position {
        let (gap, margin) = (Self::CURSOR_GAP, Self::MARGIN);
        // `DefaultTooltipPositioner`.
        let mut x = pointer.x.saturating_add(gap);
        if x.saturating_add(tooltip.width) > screen.width {
            x = x.saturating_sub(2 * gap).saturating_sub(tooltip.width);
            x = x.max(margin);
        }
        let mut y = pointer.y.saturating_sub(gap);
        y = y.min(
            screen
                .height
                .saturating_sub(tooltip.height)
                .saturating_sub(3),
        );

        if y < margin {
            y = pointer.y.saturating_add(gap);
        }
        // The start wins, so that one larger than the screen can be read from there.
        let fit = |at: i32, screen: i32, size: i32| {
            let last = screen.saturating_sub(size).saturating_sub(margin);
            at.min(last).max(margin)
        };
        Position::of(
            fit(x, screen.width, tooltip.width),
            fit(y, screen.height, tooltip.height),
        )
    }
}

/// `DrawerHelper`. Boxes are a position and a size, for they are drawn at fractions of a pixel.
pub struct DrawerHelper;

impl DrawerHelper {
    /// The width of a fluid's sprite.
    const TILE: f32 = 16.0;

    /// `drawBorder` — the four bars of a border that wide: around the box, or for a negative one inside
    /// of it. They do not overlap, so that a translucent one is even.
    pub fn border(position: Vec2, size: Vec2, border: f32) -> [(Vec2, Vec2); 4] {
        let bar = |x, y, width, height| (position + Vec2::new(x, y), Vec2::new(width, height));
        let Vec2 {
            x: width,
            y: height,
        } = size;
        if border >= 0.0 {
            let across = width + 2.0 * border;
            return [
                bar(-border, height, across, border),
                bar(-border, 0.0, border, height),
                bar(width, 0.0, border, height),
                bar(-border, -border, across, border),
            ];
        }
        let border = -border;
        let (across, down) = (width - border, height - border);
        [
            bar(0.0, 0.0, across, border),
            bar(0.0, border, border, down),
            bar(border, down, across, border),
            bar(across, 0.0, border, down),
        ]
    }

    /// `drawFluidForGui` — the box, covered with a sprite of 16 pixels from its bottom left corner up.
    /// The last in a row and a column are cut off: such a tile shows that much of the sprite, counted
    /// from its left and its top.
    pub fn fluid_tiles(position: Vec2, size: Vec2) -> impl Iterator<Item = (Vec2, Vec2)> {
        // What is left for tile number `at` of that many pixels.
        let rest = |at: u32, whole: f32| (whole - at as f32 * Self::TILE).min(Self::TILE);
        let count = |whole: f32| {
            let tiles = (whole / Self::TILE).ceil();
            if tiles.is_finite() { tiles as u32 } else { 0 }
        };
        (0..count(size.x)).flat_map(move |column| {
            (0..count(size.y)).map(move |row| {
                let tile = Vec2::new(rest(column, size.x), rest(row, size.y));
                let left = column as f32 * Self::TILE;
                let top = size.y - row as f32 * Self::TILE - tile.y;
                (position + Vec2::new(left, top), tile)
            })
        })
    }
}

// ---- values ----

/// `TextFormattingUtil` — amounts short enough for a slot.
pub struct TextFormattingUtil;

impl TextFormattingUtil {
    /// `formatLongToCompactString` — `1.5k` for 1500. Numbers of up to `precision` digits stay whole.
    pub fn format_compact(value: i64, precision: u32) -> String {
        Self::compact(value, precision, ["", "k", "M", "G", "T", "P", "E"])
    }

    /// `formatLongToCompactStringBuckets` — the same for an amount of a fluid in thousandths of a
    /// bucket: `1.5` for 1500, and `250m` for 250. The caller puts the `B` after it.
    pub fn format_compact_buckets(value: i64, precision: u32) -> String {
        if value == 0 {
            return "0".to_owned();
        }
        Self::compact(value, precision, ["m", "", "k", "M", "G", "T", "P"])
    }

    /// With a suffix for each power of a thousand an `i64` can have.
    fn compact(value: i64, precision: u32, suffixes: [&str; 7]) -> String {
        let sign = if value < 0 { "-" } else { "" };
        let value = value.unsigned_abs();
        let is_short = 10_u64
            .checked_pow(precision)
            .is_none_or(|limit| value < limit);
        if is_short || value < 1000 {
            return format!("{sign}{value}{}", suffixes[0]);
        }
        let power = value.ilog10() / 3;
        let tenths = value / (1000_u64.pow(power) / 10);
        let suffix = suffixes[power as usize];
        // Two digits are enough: `1.5k` and `15k`, and not `15.5k`.
        if tenths < 100 && !tenths.is_multiple_of(10) {
            format!("{sign}{}.{}{suffix}", tenths / 10, tenths % 10)
        } else {
            format!("{sign}{}{suffix}", tenths / 10)
        }
    }
}

/// `UISoundUtils` — a sound for the interface to make. Playing it takes the game.
#[derive(Clone, Debug, PartialEq)]
pub struct UISound {
    /// Its id.
    pub id: String,
    /// How much faster than recorded.
    pub pitch: f32,
    /// How loud.
    pub volume: f32,
}

impl UISound {
    /// `playSound(event)`, at the volume all of them have.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            pitch: 1.0,
            volume: 0.25,
        }
    }

    /// `playButtonClickSound`.
    pub fn button_click() -> Self {
        Self::new("minecraft:ui.button.click")
    }
}

/// `PerTickIntCounter` — a number that is back at its default in every tick.
#[derive(Clone, Copy, Debug)]
pub struct PerTickIntCounter {
    default: i32,
    value: i32,
    tick: i64,
}

impl PerTickIntCounter {
    /// `new PerTickIntCounter(defaultValue)`.
    pub fn new(default: i32) -> Self {
        Self {
            default,
            value: default,
            tick: 0,
        }
    }

    /// `get`, at the game time `tick`.
    pub fn get(&mut self, tick: i64) -> i32 {
        if tick != self.tick {
            (self.tick, self.value) = (tick, self.default);
        }
        self.value
    }

    /// `increment`, at the game time `tick`. It stops at the largest number there is.
    pub fn increment(&mut self, tick: i64, by: i32) {
        self.value = self.get(tick).saturating_add(by);
    }
}

#[cfg(test)]
mod tests {
    use super::super::widget::ModularUI;
    use super::super::widget::fixture::{Kit, restyle};
    use super::*;
    use crate::utils::assets::{AssetLayer, AssetMounts, PackAssets};
    use crate::utils::scope::Scope;
    use std::cell::Cell;
    use std::path::Path;

    // ---- trees ----

    fn keys<K: Clone + PartialEq, V: Clone>(node: &TreeNode<K, V>) -> Vec<K> {
        node.children()
            .iter()
            .map(|child| child.key().clone())
            .collect()
    }

    #[test]
    fn a_branch_is_gone_on_with() {
        let mut builder = TreeBuilder::new("root");
        assert!(builder.is_empty());
        builder
            .leaf("b", 1)
            .branch("a", |a| {
                a.leaf("a1", 2).content(9);
            })
            .branch("a", |a| {
                a.leaf("a2", 3).leaf("a1", 4);
                // Left open, and closed one time too often, by what is called in between.
                a.start_branch("open");
            })
            .dive_branch(["b", "deep"], |deep| {
                deep.leaf("leaf", 5);
                deep.end_branch().end_branch().end_branch().end_branch();
            })
            .leaf("c", 6)
            .remove(&"none");
        assert_eq!(*builder.current().key(), "root");
        let root = builder.build();
        assert_eq!(
            format!("{root:?}"),
            r#""root"["b"["deep"["leaf"]], "a"["a1", "a2", "open"], "c"]"#
        );
        let a = root.child(&"a").unwrap();
        assert_eq!(
            (a.content(), a.child(&"a1").unwrap().content()),
            (Some(9), Some(4))
        );
        assert_eq!(
            root.child(&"b").unwrap().content(),
            Some(1),
            "a leaf before"
        );
    }

    #[test]
    fn a_node_knows_where_it_is() {
        let root = TreeNode::<_, ()>::new("root");
        let a = root.create_child("a");
        let first = a.create_child("x");
        let second = a.create_child("x");
        let elsewhere = root.create_child("b").create_child("x");
        assert_eq!((root.depth(), a.depth(), second.depth()), (0, 1, 2));
        assert_eq!((root.sibling_index(), a.sibling_index()), (None, Some(0)));
        assert!(
            first == second && first != elsewhere,
            "the same keys from the root down"
        );
        assert_eq!(second.parent(), Some(a.clone()));
        let flat = root.flatten();
        assert_eq!(
            flat.iter().map(|node| *node.key()).collect::<String>(),
            "rootaxxbx"
        );
        assert!(a.remove_child(&"x") && a.remove_child(&"x") && !a.remove_child(&"x"));
        assert!(a.is_leaf() && !root.is_leaf());
        drop(root);
        assert_eq!(
            (flat.len(), a.parent().is_some()),
            (6, true),
            "held by the list"
        );
    }

    #[test]
    fn a_menu_has_lines_only_between_entries() {
        let names = |node: &MenuNode| -> Vec<String> {
            let name = |key: MenuKey| key.name().unwrap_or("-").to_owned();
            keys(node).into_iter().map(name).collect()
        };
        let icon = Texture::fill(-1);
        let picked = Rc::new(Cell::new(0));
        let counted = Rc::clone(&picked);
        let mut menu = MenuBuilder::default();
        menu.cross_line()
            .leaf("open", move || counted.set(counted.get() + 1))
            .cross_line()
            .cross_line()
            .disabled_leaf("save")
            .branch((icon.clone(), "more"), |more| {
                more.leaf("one", || {}).cross_line();
            })
            .branch("more", |more| {
                more.leaf("two", || {});
            })
            .branch((Texture::fill(1), "more"), |more| {
                more.leaf("three", || {});
            })
            .leaf("gone", || {})
            .remove("gone")
            .cross_line();
        assert!(!menu.is_empty());
        let root = menu.build();
        assert_eq!(names(&root), ["open", "-", "save", "more", "more"]);
        let children = root.children();
        assert_eq!(
            names(&children[3]),
            ["one", "two"],
            "the line after one is gone"
        );
        assert_eq!(*children[3].key(), (icon, "more").into());
        assert_eq!(
            names(&children[4]),
            ["three"],
            "another icon is another entry"
        );

        let handled: Vec<_> = children.iter().map(MenuBuilder::handle).collect();
        assert_eq!(handled, [true, false, false, false, false]);
        assert_eq!(picked.get(), 1);
        assert!(MenuBuilder::default().build().is_leaf());
    }

    // ---- files ----

    /// A game directory of this test's own, removed at the end of it.
    fn scratch(test: &str) -> (PathBuf, Scope<'static>) {
        let dir = std::env::temp_dir().join(format!("ldlib2-nodes-{}-{test}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let remove = dir.clone();
        let scope = Scope::new(move || {
            let _ = fs::remove_dir_all(remove);
        });
        (dir, scope)
    }

    fn files_of(game: &Path, packs: PackAssets) -> Rc<AssetFiles> {
        let mounts = AssetMounts::new(game);
        Rc::new(AssetFiles { mounts, packs })
    }

    fn names(children: &[FileNode]) -> Vec<String> {
        children
            .iter()
            .map(|node| node.name().into_owned())
            .collect()
    }

    #[test]
    fn folders_come_first_and_then_names() {
        let (dir, _scope) = scratch("order");
        for file in ["b.txt", "A.txt", "c.txt"] {
            fs::write(dir.join(file), "").unwrap();
        }
        fs::create_dir_all(dir.join("z").join("inner")).unwrap();
        let root = FileNode::new(&dir, files_of(&dir, PackAssets::default()));
        let children = root.children();
        assert_eq!(names(&children), ["z", "A.txt", "b.txt", "c.txt"]);
        assert!(children[0].is_dir() && !children[0].is_leaf() && !children[0].is_packed());
        assert!(children[1].is_file() && children[1].is_leaf());
        assert_eq!((root.depth(), children[0].depth()), (0, 1));
        assert_eq!(children[0].parent(), Some(root.clone()));
        let inner = children[0].children();
        assert!(
            !inner[0].is_leaf() && inner[0].children().is_empty(),
            "an empty folder"
        );
        assert_eq!(*inner[0].key(), dir.join("z").join("inner"));

        let missing = FileNode::new(dir.join("missing"), files_of(&dir, PackAssets::default()));
        assert!(missing.children().is_empty() && !missing.is_dir() && !missing.is_leaf());
    }

    #[test]
    fn a_listing_is_kept_until_the_folder_changes_or_it_is_old() {
        let (dir, _scope) = scratch("cache");
        fs::write(dir.join("a.txt"), "").unwrap();
        let root = FileNode::new(&dir, files_of(&dir, PackAssets::default()));
        let now = Instant::now();
        let is_same = |a: &[FileNode], b: &[FileNode]| Rc::ptr_eq(&a[0].0, &b[0].0);
        let stamp = |time: SystemTime| {
            // Windows opens a folder only when it is told that it is one.
            #[cfg(windows)]
            let folder = {
                use std::os::windows::fs::OpenOptionsExt;
                const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
                let mut options = fs::OpenOptions::new();
                options.write(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
                options.open(&dir).unwrap()
            };
            #[cfg(not(windows))]
            let folder = fs::File::open(&dir).unwrap();
            folder.set_modified(time).unwrap();
        };
        let then = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        stamp(then);
        let first = root.children_at(now);
        assert!(is_same(&first, &root.children_at(now)));
        fs::write(dir.join("a.txt"), "longer").unwrap();
        assert!(is_same(&first, &root.children_at(now)), "only written to");

        fs::write(dir.join("b.txt"), "").unwrap();
        stamp(then + Duration::from_secs(5));
        let second = root.children_at(now);
        assert_eq!(names(&second), ["a.txt", "b.txt"]);
        assert_eq!(first[0], second[0], "the same file");
        assert!(!is_same(&first, &second));

        // A change the clock of the disk was too coarse for.
        fs::remove_file(dir.join("b.txt")).unwrap();
        stamp(then + Duration::from_secs(5));
        assert_eq!(root.children_at(now + MAX_LISTING_AGE / 2).len(), 2);
        assert_eq!(root.children_at(now + MAX_LISTING_AGE).len(), 1);

        let third = root.children_at(now + MAX_LISTING_AGE);
        root.invalidate();
        assert!(!is_same(&third, &root.children_at(now + MAX_LISTING_AGE)));
    }

    #[test]
    fn a_filter_holds_all_the_way_down() {
        let (dir, _scope) = scratch("filter");
        fs::create_dir_all(dir.join("sub")).unwrap();
        for file in ["keep.fx", "drop.txt", "sub/keep.fx", "sub/drop.txt"] {
            fs::write(dir.join(file), "").unwrap();
        }
        let files = files_of(&dir, PackAssets::default());
        let is_shown = |node: &FileNode| node.is_dir() || node.name().ends_with(".fx");
        let root = FileNode::new(&dir, Rc::clone(&files));
        assert_eq!(root.children().len(), 3);
        root.set_filter(is_shown);
        let children = root.children();
        assert_eq!(names(&children), ["sub", "keep.fx"]);
        assert_eq!(names(&children[0].children()), ["keep.fx"]);

        // Several folders side by side, one of which is gone.
        let folders = vec![dir.join("sub"), dir.join("gone"), dir.clone()];
        let several = FileNode::of_folders("several", folders, files);
        assert!(several.holds_folders() && several.is_dir() && !several.is_leaf());
        assert_eq!(several.children().len(), 3);
        several.set_filter(is_shown);
        let children = several.children();
        assert_eq!(
            names(&children[..1]),
            ["sub"],
            "in the order they were given"
        );
        assert_eq!(children.len(), 2);
        assert_eq!(names(&children[1].children()), ["sub", "keep.fx"]);
    }

    #[test]
    fn a_tree_over_a_namespace_shows_what_lies_under_it() {
        let (dir, _scope) = scratch("assets");
        let game = dir.join("game");
        let own = game.join("ldlib2").join("assets").join("demo");
        let pack = dir.join("pack");
        fs::create_dir_all(own.join("ui")).unwrap();
        fs::create_dir_all(pack.join("demo").join("ui")).unwrap();
        fs::write(own.join("ui").join("mine.ui"), "").unwrap();
        for file in ["mine.ui", "theirs.ui"] {
            fs::write(pack.join("demo").join("ui").join(file), "").unwrap();
        }
        let mut packs = PackAssets::new([AssetLayer {
            root: pack,
            source: "pack".to_owned(),
        }]);
        packs.register_suffix(".ui");
        let root = FileNode::new(own.join("ui"), files_of(&game, packs));
        let children = root.children();
        assert_eq!(names(&children), ["mine.ui", "theirs.ui"]);
        assert_eq!(
            (children[0].is_packed(), children[1].is_packed()),
            (false, true)
        );
        assert_eq!(*children[1].key(), own.join("ui").join("theirs.ui"));
        assert!(children[1].is_leaf());
    }

    // ---- windows ----

    /// A window of 60 by 40 at 20, 10 in a screen of 200 by 100, with a title bar.
    fn window(kit: &Kit) -> (ModularUI, UIElement, UIElement) {
        let root = kit.element("root", "width: 100%; height: 100%");
        let window = kit.child(
            &root,
            "window",
            "position: absolute; left: 20; top: 10; width: 60; height: 40",
        );
        let title = kit.child(&window, "title", "height: 12");
        (kit.run(&root, 200, 100, ""), window, title)
    }

    fn place(ui: &ModularUI, window: &UIElement) -> (Vec2, Vec2) {
        ui.settle();
        (window.position(), window.size())
    }

    #[test]
    fn a_window_follows_the_pointer_off_the_screen_and_is_brought_back() {
        let kit = Kit::new();
        let (ui, window, title) = window(&kit);
        let ends = Rc::new(Cell::new(0));
        let counted = Rc::clone(&ends);
        let is_left = |event: &UIEvent| event.button == 0;
        let moved = window.downgrade();
        WindowDragHelper::set_drag_move(&title, &window, is_left, move |_| {
            counted.set(counted.get() + 1);
            if let Some(window) = moved.upgrade() {
                window.adapt_position_to_screen();
            }
        });
        let size = Vec2::new(60.0, 40.0);
        let grip = Vec2::new(25.0, 15.0);

        ui.mouse_pressed(grip, 1);
        assert!(!ui.is_dragging(), "with the wrong button");
        ui.mouse_pressed(grip, 0);
        let drag = ui.drag().unwrap();
        assert_eq!(drag.object(), Some(&DragMove(Vec2::new(20.0, 10.0))));
        assert_eq!(
            (drag.offset, drag.size),
            (Vec2::splat(-6.0), Vec2::splat(12.0))
        );
        ui.mouse_moved(grip + Vec2::new(30.0, 5.0));
        assert_eq!(place(&ui, &window), (Vec2::new(50.0, 15.0), size));

        // Out over the left edge, where nothing is under the pointer, and on from there.
        ui.mouse_moved(Vec2::new(-75.0, 15.0));
        assert_eq!(
            (place(&ui, &window), ui.hovered()),
            ((Vec2::new(-80.0, 10.0), size), None)
        );
        ui.mouse_moved(Vec2::new(-1075.0, 5015.0));
        assert_eq!(place(&ui, &window).0, Vec2::new(-1080.0, 5010.0));
        assert_eq!(ends.get(), 0);
        ui.mouse_released(Vec2::new(-1075.0, 5015.0), 0, Instant::now());
        assert_eq!((ui.is_dragging(), ends.get()), (false, 1));
        assert_eq!(place(&ui, &window), (Vec2::new(0.0, 60.0), size));

        ui.mouse_moved(Vec2::new(90.0, 90.0));
        assert_eq!(place(&ui, &window).0, Vec2::new(0.0, 60.0), "let go");
    }

    #[test]
    fn a_window_is_dragged_as_far_as_the_pointer_seems_to_go() {
        let kit = Kit::new();
        let (ui, window, title) = window(&kit);
        restyle(&window, "transform: scale(2)");
        ui.settle();
        WindowDragHelper::set_drag_move(&title, &window, |_| true, |_| {});
        // Twice as large around 50, 30: the title is from -10 to 14.
        let grip = Vec2::new(50.0, 0.0);
        ui.mouse_pressed(grip, 0);
        ui.mouse_moved(grip + Vec2::new(20.0, 10.0));
        assert_eq!(place(&ui, &window).0, Vec2::new(30.0, 15.0));
    }

    fn limits(handles: &[ResizeHandle]) -> BorderResize {
        BorderResize {
            border: 4.0,
            min_size: Vec2::new(30.0, 20.0),
            max_size: Vec2::new(100.0, 80.0),
            handles: handles.to_vec(),
        }
    }

    #[test]
    fn a_window_is_resized_by_its_edges() {
        let kit = Kit::new();
        let (ui, window, _) = window(&kit);
        let ends = Rc::new(Cell::new(0));
        let counted = Rc::clone(&ends);
        WindowDragHelper::set_border_resize(
            &window,
            &window,
            limits(&ResizeHandle::ALL),
            |_| true,
            |event, resize| resize.handle != ResizeHandle::Top && event.position.x < 500.0,
            move |_| counted.set(counted.get() + 1),
        );
        let drag = |from: Vec2, by: Vec2| {
            restyle(&window, "left: 20; top: 10; width: 60; height: 40");
            ui.settle();
            ui.mouse_pressed(from, 0);
            ui.mouse_moved(from + by);
            ui.mouse_released(from + by, 0, Instant::now());
            place(&ui, &window)
        };
        let boxed =
            |x: f32, y: f32, width: f32, height: f32| (Vec2::new(x, y), Vec2::new(width, height));
        let top_left = Vec2::new(21.0, 11.0);
        assert_eq!(
            drag(top_left, Vec2::new(-10.0, 5.0)),
            boxed(10.0, 15.0, 70.0, 35.0)
        );
        // Past its smallest, its other edges stay where they are.
        assert_eq!(
            drag(top_left, Vec2::splat(500.0)),
            boxed(20.0, 10.0, 60.0, 40.0),
            "refused"
        );
        assert_eq!(
            drag(top_left, Vec2::splat(300.0)),
            boxed(50.0, 30.0, 30.0, 20.0)
        );
        let bottom_right = Vec2::new(79.0, 49.0);
        assert_eq!(
            drag(bottom_right, Vec2::splat(-300.0)),
            boxed(20.0, 10.0, 30.0, 20.0)
        );
        assert_eq!(
            drag(bottom_right, Vec2::splat(300.0)),
            boxed(20.0, 10.0, 100.0, 80.0)
        );
        assert_eq!(
            drag(Vec2::new(50.0, 11.0), Vec2::NEG_Y),
            boxed(20.0, 10.0, 60.0, 40.0)
        );
        let ended = ends.get();
        assert_eq!(
            drag(Vec2::new(50.0, 30.0), Vec2::ONE),
            boxed(20.0, 10.0, 60.0, 40.0)
        );
        assert_eq!((ended, ends.get()), (6, 6), "the middle is not an edge");
    }

    #[test]
    fn resizing_moves_only_the_edges_of_its_handle() {
        use ResizeHandle::*;
        let (min, max) = (Vec2::splat(1.0), Vec2::splat(1000.0));
        for (handle, position, size) in [
            (Left, (13.0, 20.0), (97.0, 50.0)),
            (Right, (10.0, 20.0), (103.0, 50.0)),
            (Top, (10.0, 25.0), (100.0, 45.0)),
            (Bottom, (10.0, 20.0), (100.0, 55.0)),
            (TopLeft, (13.0, 25.0), (97.0, 45.0)),
            (TopRight, (10.0, 25.0), (103.0, 45.0)),
            (BottomLeft, (13.0, 20.0), (97.0, 55.0)),
            (BottomRight, (10.0, 20.0), (103.0, 55.0)),
        ] {
            let drag = DragResize {
                start: Vec2::new(10.0, 20.0),
                size: Vec2::new(100.0, 50.0),
                handle,
            };
            let moved = Vec2::new(3.0, 5.0);
            assert_eq!(
                WindowDragHelper::compute_resize_rect(&drag, moved, min, max),
                (position.into(), size.into()),
                "{handle:?}"
            );
            let (icon, size) = handle.icon();
            assert!(icon != Texture::default() && size.x > 0.0, "{handle:?}");
        }
        let drag = DragResize {
            start: Vec2::ZERO,
            size: Vec2::splat(10.0),
            handle: BottomRight,
        };
        let crossed = WindowDragHelper::compute_resize_rect(&drag, Vec2::ZERO, max, min);
        assert_eq!(crossed.1, min, "limits the wrong way round");
    }

    #[test]
    fn a_handle_is_near_an_edge_and_allowed() {
        use ResizeHandle::*;
        let kit = Kit::new();
        let (_ui, window, _) = window(&kit);
        let at = |x: f32, y: f32, handles: &[ResizeHandle]| {
            WindowDragHelper::detect_resize_handle(&window, Vec2::new(x, y), 4.0, handles)
        };
        for (x, y, expected) in [
            (20.0, 10.0, Some(TopLeft)),
            (80.0, 10.0, Some(TopRight)),
            (22.0, 49.0, Some(BottomLeft)),
            (76.0, 46.0, Some(BottomRight)),
            (24.0, 30.0, Some(Left)),
            (78.0, 30.0, Some(Right)),
            (50.0, 12.0, Some(Top)),
            (50.0, 50.0, Some(Bottom)),
            (50.0, 30.0, None),
            (24.5, 30.0, None),
            (19.0, 30.0, None),
            (50.0, 51.0, None),
        ] {
            assert_eq!(at(x, y, &ResizeHandle::ALL), expected, "{x} {y}");
        }
        assert_eq!(at(20.0, 10.0, &[Top, Left]), Some(Left));
        assert_eq!(at(20.0, 10.0, &[Bottom]), None);
        assert_eq!(at(20.0, 10.0, &[]), None);
    }

    // ---- where to draw ----

    #[test]
    fn a_tooltip_stays_inside_every_edge() {
        let screen = Size::of(200, 100);
        let place = |x: i32, y: i32, width: i32, height: i32| {
            let pointer = Position::of(x, y);
            let tooltip = Size::of(width, height);
            let placed = ClampedTooltipPositioner::position_tooltip(screen, pointer, tooltip);
            (placed.x, placed.y)
        };
        assert_eq!(place(50, 50, 40, 20), (62, 38), "up and to the right");
        assert_eq!(place(170, 50, 40, 20), (118, 38), "no room on the right");
        assert_eq!(place(50, 5, 40, 20), (62, 17), "no room above");
        assert_eq!(place(50, 98, 40, 20), (62, 76), "no room below");
        assert_eq!(place(-90, 50, 40, 20), (4, 38), "off the left edge");
        assert_eq!(place(199, 99, 40, 20), (147, 76), "in a corner");
        assert_eq!(place(0, 0, 40, 20), (12, 12), "and in the opposite one");
        assert_eq!(
            place(20, 50, 190, 20),
            (4, 38),
            "it fits nowhere beside the pointer"
        );
        assert_eq!(place(50, 50, 500, 500), (4, 4), "too large to fit at all");
        assert_eq!(place(i32::MAX, i32::MAX, 40, 20), (156, 76), "no pointer");
        assert_eq!(place(i32::MIN, i32::MIN, i32::MAX, i32::MAX), (4, 4));
    }

    #[test]
    fn a_border_has_no_gaps_and_no_overlaps() {
        let (position, size) = (Vec2::new(10.0, 20.0), Vec2::new(30.0, 40.0));
        for border in [3.0, -3.0, 0.0] {
            let bars = DrawerHelper::border(position, size, border);
            let outer = if border > 0.0 {
                size + 2.0 * border
            } else {
                size
            };
            let inner = outer - 2.0 * f32::abs(border);
            let area = |size: Vec2| size.x * size.y;
            let covered: f32 = bars.iter().map(|(_, size)| area(*size)).sum();
            assert_eq!(covered, area(outer) - area(inner), "{border}");
            let origin = (outer - size) / -2.0 + position;
            for (index, (start, size)) in bars.iter().enumerate() {
                let is_inside =
                    start.cmpge(origin).all() && (start + size).cmple(origin + outer).all();
                assert!(is_inside, "{border}: {start} {size}");
                for (other_start, other_size) in &bars[index + 1..] {
                    let low = start.max(*other_start);
                    let high = (start + size).min(other_start + other_size);
                    assert!(low.cmpge(high).any(), "{border}: they overlap");
                }
            }
        }
    }

    #[test]
    fn a_fluid_fills_its_box_from_the_bottom_left() {
        let tiles = |width: f32, height: f32| -> Vec<_> {
            DrawerHelper::fluid_tiles(Vec2::new(1.0, 2.0), Vec2::new(width, height)).collect()
        };
        assert_eq!(
            tiles(20.0, 40.0),
            [
                (Vec2::new(1.0, 26.0), Vec2::new(16.0, 16.0)),
                (Vec2::new(1.0, 10.0), Vec2::new(16.0, 16.0)),
                (Vec2::new(1.0, 2.0), Vec2::new(16.0, 8.0)),
                (Vec2::new(17.0, 26.0), Vec2::new(4.0, 16.0)),
                (Vec2::new(17.0, 10.0), Vec2::new(4.0, 16.0)),
                (Vec2::new(17.0, 2.0), Vec2::new(4.0, 8.0)),
            ]
        );
        assert_eq!(
            tiles(16.0, 16.0),
            [(Vec2::new(1.0, 2.0), Vec2::splat(16.0))]
        );
        for (width, height) in [
            (0.0, 9.0),
            (-5.0, 9.0),
            (f32::NAN, 9.0),
            (9.0, f32::INFINITY),
        ] {
            assert_eq!(tiles(width, height), [], "{width} {height}");
        }
    }

    // ---- values ----

    #[test]
    fn long_numbers_are_cut_short() {
        let format = TextFormattingUtil::format_compact;
        for (value, expected) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1k"),
            (1_099, "1k"),
            (1_234, "1.2k"),
            (1_999, "1.9k"),
            (12_345, "12k"),
            (123_456, "123k"),
            (3_456_789, "3.4M"),
            (5_000_000, "5M"),
            (i64::from(i32::MAX), "2.1G"),
            (-1_500, "-1.5k"),
            (i64::MAX, "9.2E"),
            (i64::MIN, "-9.2E"),
        ] {
            assert_eq!(format(value, 3), expected);
        }
        assert_eq!(
            (format(12_345, 5), format(123_456, 5)),
            ("12345".into(), "123k".into())
        );
        assert_eq!(format(500, 2), "500");
        assert_eq!(format(i64::MAX, 40), i64::MAX.to_string());

        let buckets = TextFormattingUtil::format_compact_buckets;
        for (value, expected) in [
            (0, "0"),
            (250, "250m"),
            (1_000, "1"),
            (1_500, "1.5"),
            (2_500_000, "2.5k"),
            (-250, "-250m"),
        ] {
            assert_eq!(buckets(value, 3), expected);
        }
        assert_eq!(buckets(1_500, 4), "1500m");
    }

    #[test]
    fn a_counter_starts_over_in_every_tick() {
        let mut counter = PerTickIntCounter::new(2);
        assert_eq!(counter.get(0), 2);
        counter.increment(7, 3);
        counter.increment(7, 1);
        assert_eq!((counter.get(7), counter.get(8), counter.get(7)), (6, 2, 2));
        counter.increment(7, i32::MAX);
        assert_eq!(counter.get(7), i32::MAX);
    }

    #[test]
    fn a_sound_is_as_loud_as_all_of_them() {
        let click = UISound::button_click();
        assert_eq!((click.pitch, click.volume), (1.0, 0.25));
        assert_eq!(click, UISound::new("minecraft:ui.button.click"));
    }
}
