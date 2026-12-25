//! `editor.ui.browser` — the asset browser: the folders of the game on the left, what is in one of them on the
//! right, and what the editor can do with it.
//!
//! # 2000 lines, and what is left of them
//!
//! `AssetBrowser` is a tree, a search box, a grid of previews, a source and a target of drags, and nine menus,
//! in one class that holds 40 fields. Taken apart, most of it is somewhere already:
//!
//! - **The tree** is a [`TreeList`] of [`FileNode`]s, as in the file dialog. Java's is, too.
//! - **The grid**, with what is selected in it, the marquee, the slider, the renaming in place and the start
//!   of a drag, is the [`Grid`] that the [resource panel](super::resource) has. Java has a copy of it.
//! - **What can be done to a resource** is [`ResourceActions`]. Java borrows the whole panel for that.
//! - **Which files are shown, and how they are sorted** is [`AssetFilter`], over a listing. It takes no
//!   element, and no disk.
//! - **The search** through all folders is a walk on a [`SearchEngine`](crate::utils::search::SearchEngine).
//!
//! That leaves [`AssetBrowser`] what none of them knows: which folder is open, and that a file is in it. The
//! menus are in a file of their own, with what they do to files.
//!
//! | File | Java |
//! |---|---|
//! | here | `AssetBrowser`: folders, the search, dragging |
//! | [`menus`] | `AssetBrowser`: menus and operations, and the prompts of `FileOps` |
//! | [`items`] | `AssetBrowser.GridEntry`, `accepts`, `sortEntries` |
//! | [`behavior`] | `ResourceBehaviorCache` |
//! | [`files`] | `FileOps` |
//! | [`search`] | `AssetSearch` |
//!
//! # The file system
//!
//! Is the real one, through [`AssetFiles`], and nobody has to supply a listing. It has what the browser asks:
//! a folder with the times and sizes of what is in it, the packs under it, and where a file is read from.
//! What changes files is `std::fs`, in [`files`]. Two things are the system's and not a file's: showing a
//! folder in a window is [`Game::open_folder`](crate::gui::ui::elements::Game::open_folder), and opening a
//! file with whatever it is for is [`ResourceHost::open_file`].
//!
//! # What was dropped
//!
//! - `setRoot` and `reset`. Mounts do not change under a browser here, for they are in the [`AssetFiles`] it
//!   was made with. Kinds of resources do: [`AssetBrowser::set_resources`].
//! - `requestGridRebuild`, which puts everything off to the next tick, for in Java an event must not change
//!   the elements it is going through. Here it may.
//! - `ClipboardManager`, which holds the files. The [`Game`](crate::gui::ui::elements::Game) has a clipboard
//!   of text, so that gets their paths, and the browser remembers what it put there. It pastes files for as
//!   long as that is what the clipboard has, and never because somebody else wrote paths into it.
//!
//! # Deviations
//!
//! - One resource can be dragged to another folder. In Java only several at a time can, for one alone is
//!   dragged as what it is, and no longer known to be a file.
//! - The first 500 results of a search are the first in the order they are shown in, and not those that were
//!   found first.

pub mod behavior;
pub mod files;
pub mod items;
pub mod menus;
pub mod search;

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use glam::Vec2;
use taffy::{AlignItems, FlexDirection, Position};

pub use items::{AssetFilter, AssetItem, AssetKind, SortBy};
pub use search::AssetSearch;

use self::behavior::Behaviors;
use self::files::{is_descendant, is_folder};
use super::resource::grid::{set_tool_icon, tool, weakly};
use super::resource::kind::picture;
use super::resource::{
    CellLook, Grid, GridEvent, ResourceActions, ResourceHost, ResourceLibrary, ResourcePath,
    Resources, below, dragged, open_menu, toolbar,
};
use crate::gui::texture::FileIcons;
use crate::gui::ui::elements::container::SplitView;
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::file_dialog::name_of;
use crate::gui::ui::elements::keywords::{Axis, ScrollerMode, Vertical};
use crate::gui::ui::elements::scroll::ScrollerView;
use crate::gui::ui::elements::skin::{self, icon, texture};
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::text_field::TextField;
use crate::gui::ui::elements::tree_list::{TreeList, TreeOptions};
use crate::gui::ui::elements::{Bindable, Own, Toolkit, method};
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::util::{FileNode, ITreeNode};
use crate::gui::ui::widget::{Drag, EventKind, Plain, UIElement, UIEvent, WeakUIElement, Widget};
use crate::utils::assets::{AssetEntry, AssetFiles, normalize, relative, spell};

const FULL: Length = Length::Percent(100.0);
/// `POLL_INTERVAL` — how many ticks there are between two looks at the open folder.
const POLL_INTERVAL: u32 = 10;
/// `LIVE_THUMBNAIL_LIMIT` — beyond so many resources they have the icon of their kind. A picture of one may
/// be a whole scene.
const PREVIEW_LIMIT: usize = 200;
/// `SEARCH_LIMIT` — a search stops at so many results.
const SEARCH_LIMIT: usize = 2_000;
/// `SEARCH_SHOWN_LIMIT` — and so many are shown.
const SEARCH_SHOWN_LIMIT: usize = 500;
/// `SEARCH_DEBOUNCE_MS`, in ticks — how long after the last letter it begins.
const SEARCH_DELAY: u32 = 3;
/// `ColorPattern.RED`, for a resource that cannot be read.
const RED: i32 = 0xff9d_0122_u32 as i32;
/// `ColorPattern.T_GREEN`, over what something can be dropped on.
const DROP_LIGHT: &str = "#8833ff00";

/// `DraggedAssets` — what is dragged out of the browser when it is not one resource. For whoever takes files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraggedAssets(pub Vec<PathBuf>);

/// What was dragged, and the files it stood for.
type LastDrag = (Rc<dyn Any>, Vec<PathBuf>);

/// `ClipboardAssets`, and the text that stands for them.
struct Copied {
    files: Vec<PathBuf>,
    is_cut: bool,
    text: String,
}

/// `DropHandler` — something else that can be dropped on a folder, and becomes files there: a part of a scene
/// that is saved as an asset, say.
pub trait DropHandler {
    /// `accepts`.
    fn accepts(&self, drag: &Drag, folder: &Path) -> bool;

    /// `drop`.
    fn put(&self, drag: &Drag, folder: &Path);
}

/// A search through all folders, and what came of it.
struct Running {
    search: AssetSearch,
    hits: Vec<AssetEntry>,
    /// `searchReplacesGrid` — what is shown stays until this one is done.
    is_again: bool,
    is_done: bool,
}

/// `AssetBrowser`. See the module header.
pub struct AssetBrowser {
    kit: Toolkit,
    own: Own,
    host: Rc<dyn ResourceHost>,
    files: Rc<AssetFiles>,
    resources: RefCell<Resources>,
    icons: FileIcons,
    /// `splitView`, a [`SplitView`].
    pub split: UIElement,
    /// `tree`, a [`TreeList`] of [`FileNode`]s.
    pub tree: UIElement,
    /// `treeScroller`, a [`ScrollerView`].
    pub tree_view: UIElement,
    /// `searchField`, a [`TextField`].
    pub field: UIElement,
    /// `breadcrumb` — the folders the open one is in. While all are searched, how that goes.
    pub crumbs: UIElement,
    /// `gridScroller` and `bottomBar`, a [`Grid`] of [`AssetItem`]s.
    pub grid: UIElement,
    all_tool: UIElement,
    filter_tool: UIElement,
    scope_tool: UIElement,
    /// `roots` — the root, and the folder of each mount that is not in it.
    roots: Rc<Vec<PathBuf>>,
    folder: RefCell<PathBuf>,
    behaviors: Behaviors,
    filter: RefCell<AssetFilter>,
    is_global: Cell<bool>,
    running: RefCell<Option<Running>>,
    /// `searchDueAt` — in how many ticks a search begins.
    due: Cell<Option<u32>>,
    stamp: Cell<Option<(SystemTime, usize)>>,
    ticks: Cell<u32>,
    copied: RefCell<Option<Copied>>,
    /// The last thing that was dragged out of the grid, and which files that was.
    dragged: RefCell<Option<LastDrag>>,
    pressed: RefCell<Option<PathBuf>>,
    drop_light: UIElement,
    drop_handlers: RefCell<Vec<Rc<dyn DropHandler>>>,
    filter_menu: RefCell<WeakUIElement>,
}

impl AssetBrowser {
    /// `new AssetBrowser(editor, root)`, for the folder `root`, which Java has as `ldlib2` in the game's. It is
    /// made if it is not there.
    pub fn new(
        kit: &Toolkit,
        host: &Rc<dyn ResourceHost>,
        files: &Rc<AssetFiles>,
        resources: Resources,
        root: &Path,
    ) -> Self {
        let root = normalize(&files.mounts.game().join(root));
        // Without it there is nothing to show, and that is what is shown then.
        let _ = fs::create_dir_all(&root);
        let mounted = files.mounts.all().map(|mount| mount.directory.clone());
        let mounted = mounted.filter(|own| relative(own, &root).is_none() && own.is_dir());
        let roots = Rc::new(
            std::iter::once(root.clone())
                .chain(mounted)
                .collect::<Vec<_>>(),
        );

        let tools = kit.clone();
        let grid = Grid::new(kit, move |item: &AssetItem| {
            let shown = match (&item.kind, &item.value) {
                (AssetKind::Resource(own), Some(value)) => (own.kind.preview)(&tools, value),
                _ => picture(&tools, item.icon.clone()),
            };
            CellLook {
                class: match item.kind {
                    AssetKind::Folder => "__asset-browser_entry-directory__",
                    AssetKind::Resource(_) => "__asset-browser_entry-resource__",
                    _ => "__asset-browser_entry-file__",
                },
                tooltips: item.tooltips.clone(),
                is_locked: item.is_packed,
                ..CellLook::new(shown)
            }
        });
        let crumbs = kit.part("__asset-browser_breadcrumb__");
        let layout = crumbs.layout();
        layout.width(FULL).height(11.0).padding_horizontal(2.0);
        layout.flex_direction(FlexDirection::Row);
        layout.align_items(Some(AlignItems::Center));
        crumbs.style().set_overflow_visible(false);
        let drop_light = kit.part("__asset-browser_drop-light__");
        let layout = drop_light.layout();
        layout.position_type(Position::Absolute);
        layout.left(0.0).top(0.0).width(FULL).height(FULL);
        drop_light.set_allow_hit_test(false);
        drop_light.style().set_background(texture(DROP_LIGHT));
        drop_light.mark_as_internal();
        let (tree, tree_view) = Self::make_tree(kit, files, &roots);
        let blank = || kit.element(Plain);
        Self {
            kit: kit.clone(),
            own: Own::default(),
            host: Rc::clone(host),
            files: Rc::clone(files),
            resources: RefCell::new(resources),
            icons: FileIcons::default(),
            split: kit.element(SplitView::new(kit, Axis::Horizontal)),
            tree,
            tree_view,
            field: kit.element(TextField::new(kit)),
            crumbs,
            grid: kit.element(grid),
            all_tool: blank(),
            filter_tool: blank(),
            scope_tool: blank(),
            roots,
            folder: RefCell::new(root),
            behaviors: Behaviors::default(),
            filter: RefCell::default(),
            is_global: Cell::new(false),
            running: RefCell::default(),
            due: Cell::new(None),
            stamp: Cell::new(None),
            ticks: Cell::new(0),
            copied: RefCell::default(),
            dragged: RefCell::default(),
            pressed: RefCell::default(),
            drop_light,
            drop_handlers: RefCell::default(),
            filter_menu: RefCell::default(),
        }
    }

    /// `setupTree` and `createTreeNodeUI`. A row is as wide as its name, so that a deep tree is scrolled
    /// sideways and not cut off.
    fn make_tree(
        kit: &Toolkit,
        files: &Rc<AssetFiles>,
        roots: &Rc<Vec<PathBuf>>,
    ) -> (UIElement, UIElement) {
        let is_several = roots.len() > 1;
        let root = if is_several {
            FileNode::of_folders(&roots[0], roots.to_vec(), Rc::clone(files))
        } else {
            FileNode::new(&roots[0], Rc::clone(files))
        };
        root.set_filter(FileNode::is_dir);
        let (tools, own, tops) = (kit.clone(), Rc::clone(files), Rc::clone(roots));
        let tree = TreeList::new(kit, move |node: &FileNode| {
            let row = tools.part("__asset-browser_tree-node__");
            let layout = row.layout();
            layout.height(10.0).gap_all(2.0);
            layout.flex_direction(FlexDirection::Row);
            let mark = |name: &str| {
                let mark = tools.element(Plain);
                mark.layout().height(FULL).aspect_ratio(Some(1.0));
                mark.style().set_background(icon(name));
                mark
            };
            let name = tools.element(TextElement::new(&tools));
            name.layout().height(FULL);
            name.style().set(P::ADAPTIVE_WIDTH, true);
            name.style().set(P::VERTICAL_ALIGN, Vertical::Center);
            if let Some(label) = name.widget::<TextElement>() {
                label.set_text(Text::literal(folder_name(&own, &tops, node.key())));
            }
            row.add_child(&mark("folder"));
            row.add_child(&name);
            let lang = tools.game.localization();
            let mount = own.mounts.containing(node.key());
            let mount = mount.filter(|mount| mount.is_folder(node.key()));
            if let Some(mount) = mount {
                let folder = mount.directory.display();
                let tip = lang.format("editor.assets.mounted", &[&mount.namespace, &folder]);
                row.style().set_tooltips(vec![tip]);
            } else if node.is_packed() {
                row.add_child(&mark("edit_off"));
                row.style()
                    .set_tooltips(vec![read_only_tip(&tools, &own, node.key())]);
            }
            row
        });
        let tree = kit.element(tree);
        if let Some(list) = tree.widget::<TreeList<FileNode>>() {
            list.set_options(TreeOptions {
                hides_root: is_several,
                fits_content: true,
                ..TreeOptions::default()
            });
            list.set_root(Some(root));
        }
        let view = kit.element(ScrollerView::new(kit));
        view.layout().width(FULL).height(FULL);
        view.style().set(P::SCROLLER_VIEW_MODE, ScrollerMode::Both);
        tree.mark_as_internal();
        if let Some(view) = view.widget::<ScrollerView>() {
            view.container.add_child(&tree);
        }
        (tree, view)
    }

    fn grid(&self) -> Option<&Grid<AssetItem>> {
        self.grid.widget()
    }

    fn list(&self) -> Option<&TreeList<FileNode>> {
        self.tree.widget()
    }

    fn translated(&self, key: &str, with: &[&dyn std::fmt::Display]) -> String {
        self.kit.game.localization().format(key, with)
    }

    // ---- folders ----

    /// `getCurrentDirectory`.
    pub fn folder(&self) -> PathBuf {
        self.folder.borrow().clone()
    }

    /// `roots` — where the tree begins.
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// The kinds of resources that are told from other files.
    pub fn resources(&self) -> Resources {
        self.resources.borrow().clone()
    }

    /// `reset` — goes by other kinds of resources, for another project was opened.
    pub fn set_resources(&self, resources: Resources) {
        self.resources.replace(resources);
        self.behaviors.set_folder(&self.folder());
        self.refresh();
    }

    /// `rootOf` — the root a file is in, the innermost if one is in another, and the way from there.
    fn root_of(&self, file: &Path) -> Option<(&Path, PathBuf)> {
        let file = normalize(&self.files.mounts.game().join(file));
        let inside = self.roots.iter().filter_map(|root| {
            let way = relative(&file, root)?;
            Some((root.as_path(), way.to_owned()))
        });
        inside.min_by_key(|(_, way)| way.components().count())
    }

    /// `spelledFromRoot` — the path that the tree and the grid have for a file, however it was given.
    fn spelled(&self, file: &Path) -> Option<PathBuf> {
        let (root, way) = self.root_of(file)?;
        Some(if way.as_os_str().is_empty() {
            root.to_owned()
        } else {
            root.join(way)
        })
    }

    /// `openDirectory` — shows what is in a folder, and ends a search through all of them. False when it is
    /// none, or in no root.
    pub fn open(&self, folder: &Path) -> bool {
        let folder = self.spelled(folder);
        let Some(folder) = folder.filter(|folder| is_folder(&self.files, folder)) else {
            return false;
        };
        if self.is_searching() {
            self.stop_search();
            self.filter.borrow_mut().query.clear();
            if let Some(field) = self.field.widget::<TextField>() {
                field.set_value(String::new(), false);
            }
        }
        if let Some(grid) = self.grid() {
            grid.select_none();
        }
        self.folder.replace(folder.clone());
        self.behaviors.set_folder(&folder);
        self.show_crumbs();
        self.show_in_tree(&folder);
        self.refresh();
        true
    }

    /// `revealFile` — opens the folder a file is in, and selects it there. False when it is not to be seen.
    pub fn reveal(&self, file: &Path) -> bool {
        let Some(file) = self.spelled(file) else {
            return false;
        };
        if !file.parent().is_some_and(|folder| self.open(folder)) {
            return false;
        }
        self.select(&file)
    }

    /// Selects a file of the open folder, and scrolls to it.
    fn select(&self, file: &PathBuf) -> bool {
        let Some(grid) = self.grid() else {
            return false;
        };
        grid.select_all_of([file.clone()]);
        grid.scroll_to(file);
        grid.is_selected(file)
    }

    /// `syncTree`.
    fn show_in_tree(&self, folder: &Path) {
        let (Some(list), Some((home, way))) = (self.list(), self.root_of(folder)) else {
            return;
        };
        let tops = match list.root() {
            Some(root) if root.holds_folders() => root.children(),
            root => root.into_iter().collect(),
        };
        let top = tops.into_iter().find(|top| top.key() == home);
        let node = top.and_then(|top| {
            way.iter().try_fold(top, |node, name| {
                let next = node.key().join(name);
                node.children()
                    .into_iter()
                    .find(|child| *child.key() == next)
            })
        });
        if let Some(node) = node {
            list.expand_along_path(&node);
            // Whoever hears of it would open the folder again.
            list.set_selected([node], false);
        }
    }

    /// `rebuildBreadcrumb`.
    fn show_crumbs(&self) {
        self.crumbs.clear_children();
        if self.is_searching() {
            let status = self.kit.text_row(Text::literal(self.search_status()));
            status.add_class("__asset-browser_search-status__");
            status.layout().flex(Some(1.0)).height(FULL);
            status.style().set(P::FONT_SIZE, 7.0);
            self.crumbs.add_child(&status);
            return;
        }
        let Some(own) = self.own.get() else {
            return;
        };
        let folder = self.folder();
        let Some((home, _)) = self.root_of(&folder) else {
            return;
        };
        let ways = folder
            .ancestors()
            .take_while(|way| relative(way, home).is_some());
        let mut ways: Vec<_> = ways.collect();
        ways.reverse();
        for (index, way) in ways.into_iter().enumerate() {
            if index > 0 {
                let line = self.kit.element(TextElement::new(&self.kit));
                line.layout().height(FULL);
                line.style().set(P::ADAPTIVE_WIDTH, true);
                line.style().set(P::VERTICAL_ALIGN, Vertical::Center);
                line.style().set(P::FONT_SIZE, 7.0);
                if let Some(line) = line.widget::<TextElement>() {
                    line.set_text(Text::literal("/"));
                }
                self.crumbs.add_child(&line);
            }
            let segment = self.kit.element(Button::new(&self.kit));
            segment.add_class("__asset-browser_breadcrumb-segment__");
            let layout = segment.layout();
            layout
                .height(FULL)
                .padding_horizontal(2.0)
                .padding_vertical(0.0);
            let style = segment.style();
            style.set(P::BASE_BACKGROUND, Texture::default());
            style.set(P::HOVER_BACKGROUND, texture(skin::T_WHITE));
            style.set(P::PRESSED_BACKGROUND, texture(skin::T_GRAY));
            if let Some(button) = segment.widget::<Button>() {
                button.text.style().set(P::FONT_SIZE, 7.0);
                let name = folder_name(&self.files, &self.roots, way);
                button.set_text(Text::literal(name));
                let way = way.to_owned();
                let open = weakly(&own, move |own: &Self, ()| {
                    own.open(&way);
                });
                button.on_click(move |_| open(()));
            }
            self.crumbs.add_child(&segment);
        }
    }

    // ---- what is shown ----

    /// `getSortMode`, `isShowAllFiles`, `getTypeFilter` and so on.
    pub fn filter(&self) -> AssetFilter {
        self.filter.borrow().clone()
    }

    /// `setSortMode`, `setShowAllFiles`, `toggleTypeFilter` and so on. The query is the field's to say.
    pub fn set_filter(&self, filter: AssetFilter) {
        let query = self.filter.borrow().query.clone();
        self.filter.replace(AssetFilter { query, ..filter });
        self.show_tools();
        self.show_hits_or_folder();
    }

    fn show_tools(&self) {
        let filter = self.filter.borrow();
        for (tool, is_on, on, off) in [
            (&self.all_tool, filter.shows_all, "eye", "eye_off"),
            (
                &self.filter_tool,
                filter.kinds.is_empty(),
                "filter",
                "filter_check",
            ),
            (&self.scope_tool, self.is_global.get(), "global", "local"),
        ] {
            if let Some(tool) = tool.children().first() {
                set_tool_icon(tool, if is_on { on } else { off });
            }
        }
    }

    /// `getDisplayMode` and `getUiWidth` — whether it is a list, and how large a cell is. The browser's own:
    /// the panels of the kinds have theirs.
    pub fn look(&self) -> (bool, i32) {
        self.grid().map_or((false, 30), Grid::look)
    }

    /// `setDisplayMode` and `setUiWidth`.
    pub fn set_look(&self, (is_list, width): (bool, i32)) {
        if let Some(grid) = self.grid() {
            grid.set_look(is_list, width);
        }
    }

    /// The files that are shown, in order.
    pub fn shown(&self) -> Vec<PathBuf> {
        self.grid().map(Grid::order).unwrap_or_default()
    }

    /// `getSelectedFiles`, the first selected first.
    pub fn selected(&self) -> Vec<PathBuf> {
        self.grid().map(Grid::selected).unwrap_or_default()
    }

    /// `rebuildGrid` — lists the open folder again, or searches again.
    pub fn refresh(&self) {
        if self.is_searching() {
            if self.due.get().is_none() {
                let is_again = self.running.borrow().is_some();
                self.start_search(is_again);
            }
            return;
        }
        let folder = self.folder();
        // Before it is read, or what changes meanwhile would not be seen.
        self.stamp.set(stamp_of(&folder));
        self.behaviors.refresh();
        self.show_items(self.files.list(&folder), None);
        self.behaviors.mark_shown();
    }

    fn show_hits_or_folder(&self) {
        if self.is_searching() {
            self.show_hits();
        } else {
            self.refresh();
        }
    }

    /// Shows those of the entries that pass the filter, in its order, and no more than `limit`.
    fn show_items(&self, listed: Vec<AssetEntry>, limit: Option<usize>) {
        let Some(grid) = self.grid() else {
            return;
        };
        let filter = self.filter();
        let items = listed.into_iter().map(|entry| self.item(entry));
        let mut items: Vec<_> = items.filter(|item| filter.accepts(item)).collect();
        filter.sort(&mut items);
        items.truncate(limit.unwrap_or(usize::MAX));
        let mut previews = 0;
        for item in &mut items {
            self.look_closer(item, limit.is_some(), &mut previews);
        }
        grid.show(items);
        self.show_info();
    }

    /// What a file is, going by its name.
    fn item(&self, listed: AssetEntry) -> AssetItem {
        let AssetEntry { entry, packed } = listed;
        let whole = name_of(&entry.path);
        let resources = self.resources.borrow();
        let library = resources.of_file(&whole).filter(|_| !entry.is_dir);
        let project = || {
            self.host
                .project_type(&entry.path)
                .filter(|_| !entry.is_dir)
        };
        let suffix = || whole.rsplit_once('.').map_or("", |(_, suffix)| suffix);
        let (kind, name, type_name, icon) = if entry.is_dir {
            (
                AssetKind::Folder,
                whole.clone(),
                String::new(),
                icon("folder"),
            )
        } else if let Some(library) = library {
            let kind = &library.kind;
            let name = kind.name_in(&whole).unwrap_or(&whole).to_owned();
            let own = AssetKind::Resource(Rc::clone(library));
            (own, name, kind.name.clone(), kind.icon.clone())
        } else if let Some(project) = project() {
            let icon = project.icon_of(&entry.path);
            let type_name = project.name().to_owned();
            (AssetKind::Project, whole.clone(), type_name, icon)
        } else {
            let icon = self.icons.get(suffix());
            (AssetKind::Other, whole.clone(), suffix().to_owned(), icon)
        };
        AssetItem {
            file: entry.path,
            name,
            kind,
            type_name,
            size: entry.size,
            modified: entry.last_modified,
            is_packed: packed,
            icon,
            value: None,
            tooltips: Vec::new(),
        }
    }

    /// `createThumbnail` and `markReadOnly` — what takes more than its name, for one that is shown.
    fn look_closer(&self, item: &mut AssetItem, is_result: bool, previews: &mut usize) {
        if is_result {
            // Where it is says more than what it is read from.
            let place = self.root_of(&item.file).and_then(|(root, way)| {
                let way = spell(&way)?;
                let is_first = root == self.roots[0];
                let name = folder_name(&self.files, &self.roots, root);
                Some(if is_first {
                    way
                } else {
                    format!("{name}/{way}")
                })
            });
            item.tooltips = place.into_iter().collect();
            return;
        }
        if item.is_packed {
            item.tooltips = vec![read_only_tip(&self.kit, &self.files, &item.file)];
        }
        let AssetKind::Resource(library) = &item.kind else {
            return;
        };
        let found = self.behaviors.find(library, &item.file);
        *previews += 1;
        let is_right = match found {
            Some((provider, path)) if *previews <= PREVIEW_LIMIT => {
                item.value = provider.get(&path);
                item.value.is_some()
            }
            found => found.is_some(),
        };
        if !is_right {
            // Still there to be renamed or thrown away.
            item.icon.color = Some(RED);
        }
    }

    /// The provider, the path and what can be done, for a file of the open folder that is a resource and can
    /// be read.
    fn resource(&self, file: &Path) -> Option<(ResourceActions, ResourcePath)> {
        let library = self.library_of(file)?;
        let (_, path) = self.behaviors.find(&library, file)?;
        Some((self.actions(&library), path))
    }

    fn library_of(&self, file: &Path) -> Option<Rc<ResourceLibrary>> {
        let resources = self.resources.borrow();
        let library = resources.of_file(&name_of(file))?;
        (!is_folder(&self.files, file)).then(|| Rc::clone(library))
    }

    /// What can be done to the resources of a kind in the open folder.
    fn actions(&self, library: &Rc<ResourceLibrary>) -> ResourceActions {
        let (kit, host) = (&self.kit, &self.host);
        self.behaviors.actions(kit, host, library, &self.grid)
    }

    /// `updateBottomBar`.
    fn show_info(&self) {
        let info = match &self.selected()[..] {
            [] => String::new(),
            [file] => {
                let path = ResourcePath::of_file(&self.files.mounts, file);
                let path = path.map(|path| match self.library_of(file) {
                    // What one pastes into a project.
                    Some(_) => path.to_string(),
                    None => path.path().to_owned(),
                });
                path.unwrap_or_default()
            }
            several => self.translated("editor.resource.selected_count", &[&several.len()]),
        };
        if let Some(grid) = self.grid() {
            grid.set_info(info);
        }
    }

    /// `activate` — what clicking a file twice does: goes into a folder, edits a resource, opens a project,
    /// and leaves anything else to the system.
    pub fn activate(&self, file: &Path) {
        if is_folder(&self.files, file) {
            self.open(file);
            return;
        }
        if self.is_searching() {
            // What can be done to it is known in its own folder.
            self.reveal(file);
        }
        if let Some((actions, path)) = self.resource(file) {
            actions.open(&path);
        } else if !self.host.open_project(file) && file.exists() {
            self.host.open_file(file);
        }
    }

    // ---- the search ----

    /// `isGlobalSearchActive` — whether all folders are searched, and what is shown is what that found.
    pub fn is_searching(&self) -> bool {
        self.is_global.get() && !self.filter.borrow().query.is_empty()
    }

    /// `isGlobalSearch`.
    pub fn is_global(&self) -> bool {
        self.is_global.get()
    }

    /// `setGlobalSearch` — whether the field searches all folders, or only the open one.
    pub fn set_global(&self, is_global: bool) {
        let was_searching = self.is_searching();
        if self.is_global.replace(is_global) == is_global {
            return;
        }
        self.show_tools();
        let tip = if is_global {
            "editor.assets.search_global"
        } else {
            "editor.assets.search"
        };
        self.field.style().set_tooltips(vec![tip.to_owned()]);
        if self.is_searching() {
            self.due.set(Some(0));
            self.show_crumbs();
        } else if was_searching {
            self.stop_search();
            self.show_crumbs();
            self.refresh();
        }
    }

    /// `searchField.setText`.
    pub fn set_query(&self, query: &str) {
        if let Some(field) = self.field.widget::<TextField>() {
            field.set_value(query.to_owned(), true);
        }
    }

    /// `onSearchTextChanged`.
    fn on_query(&self, query: &str) {
        let was_searching = self.is_searching();
        self.filter.borrow_mut().query = query.trim().to_lowercase();
        if self.is_searching() {
            self.due.set(Some(SEARCH_DELAY));
            if !was_searching {
                self.show_crumbs();
            }
            return;
        }
        if was_searching {
            // To what was found, if something of that is selected.
            let picked = self.grid().and_then(Grid::primary);
            self.stop_search();
            if picked.is_some_and(|file| self.reveal(&file)) {
                return;
            }
            self.show_crumbs();
        }
        self.refresh();
    }

    fn start_search(&self, is_again: bool) {
        self.due.set(None);
        let query = self.filter.borrow().query.clone();
        let resources = self.resources.borrow();
        let suffixes = resources.iter().map(|own| own.kind.suffix()).collect();
        let roots = self.roots.to_vec();
        // The one before is cancelled.
        self.running.take();
        let search = AssetSearch::start(&self.files, roots, &query, suffixes, SEARCH_LIMIT);
        drop(resources);
        match search {
            Ok(search) => {
                self.running.replace(Some(Running {
                    search,
                    hits: Vec::new(),
                    is_again,
                    is_done: false,
                }));
            }
            // Java would fail. There may be a thread to spare in a moment.
            Err(_) => self.due.set(Some(SEARCH_DELAY)),
        }
        if !is_again {
            self.show_items(Vec::new(), Some(0));
        }
        self.show_crumbs();
    }

    fn stop_search(&self) {
        self.running.take();
        self.due.set(None);
    }

    /// `tickSearch`.
    fn poll_search(&self) {
        match self.due.get() {
            Some(0) => self.start_search(false),
            Some(ticks) => self.due.set(Some(ticks - 1)),
            None => {}
        }
        let mut running = self.running.borrow_mut();
        let Some(own) = running.as_mut().filter(|own| !own.is_done) else {
            return;
        };
        // Asked first, so that nothing comes after the last look.
        own.is_done = own.search.is_finished();
        let found = own.search.take();
        let has_news = own.is_done || !found.is_empty();
        own.hits.extend(found);
        let is_shown = has_news && (own.is_done || !own.is_again);
        drop(running);
        if is_shown {
            self.show_hits();
        }
    }

    /// `renderSearchHits`.
    fn show_hits(&self) {
        let running = self.running.borrow();
        let hits = running.as_ref().map(|own| own.hits.clone());
        drop(running);
        self.show_items(hits.unwrap_or_default(), Some(SEARCH_SHOWN_LIMIT));
        self.show_crumbs();
    }

    /// `updateSearchStatus`.
    fn search_status(&self) -> String {
        let shown = self.shown().len();
        let running = self.running.borrow();
        let key = match running.as_ref().filter(|own| own.is_done) {
            _ if self.due.get().is_some() => "editor.assets.search_running",
            None => "editor.assets.search_running",
            Some(own) if own.search.is_truncated() || shown >= SEARCH_SHOWN_LIMIT => {
                "editor.assets.search_truncated"
            }
            Some(_) => "editor.assets.search_done",
        };
        self.translated(key, &[&name_of(&self.roots[0]), &shown])
    }

    // ---- while it is there ----

    /// `screenTick` and `tickBehaviors` — follows the disk, so that nobody has to ask it to.
    fn on_tick(&self) {
        let is_stale = self.behaviors.poll();
        if self.is_searching() {
            // There is no one folder to look at. What is done here to files searches again.
            self.poll_search();
            return;
        }
        self.ticks.set(self.ticks.get() + 1);
        let is_due = self.ticks.get() >= POLL_INTERVAL;
        if is_due {
            self.ticks.set(0);
        }
        if is_stale || is_due && stamp_of(&self.folder()) != self.stamp.get() {
            self.on_files_changed();
        }
    }

    /// `afterStructureChange` — shows what is there now, or the root when the open folder is gone.
    fn on_files_changed(&self) {
        if !is_folder(&self.files, &self.folder()) {
            self.open(&self.roots[0]);
        } else {
            self.refresh();
        }
    }

    // ---- dragging ----

    /// `addDropHandler`.
    pub fn add_drop_handler(&self, handler: Rc<dyn DropHandler>) {
        self.drop_handlers.borrow_mut().push(handler);
    }

    /// `removeDropHandler`. False when it is none of them.
    pub fn remove_drop_handler(&self, handler: &Rc<dyn DropHandler>) -> bool {
        let mut handlers = self.drop_handlers.borrow_mut();
        let at = handlers.iter().position(|own| Rc::ptr_eq(own, handler));
        at.map(|at| handlers.remove(at)).is_some()
    }

    /// `dragPayloadOf` — a resource is dragged as what its kind says, so that whoever takes one from the
    /// resource panel takes it from here.
    fn make_drag(&self, files: &[PathBuf]) -> Option<Drag> {
        let item = self.grid()?.item(files.last()?)?;
        let resource = self.resource(files.first()?).filter(|_| files.len() == 1);
        let payload = resource.and_then(|(actions, path)| {
            let value = actions.provider.get(&path)?;
            Some((actions.library.kind.payload)(&path, &value))
        });
        let drag = match payload {
            Some(payload) => dragged(payload, item.icon),
            None => dragged(DraggedAssets(files.to_vec()), item.icon),
        };
        let payload = Rc::clone(&drag.payload);
        self.dragged.replace(Some((payload, files.to_vec())));
        Some(drag)
    }

    /// The files that are dragged, if it is files.
    fn files_of(&self, drag: &Drag) -> Vec<PathBuf> {
        if let Some(DraggedAssets(files)) = drag.object() {
            return files.clone();
        }
        let last = self.dragged.borrow();
        let last = last
            .as_ref()
            .filter(|(payload, _)| Rc::ptr_eq(payload, &drag.payload));
        last.map(|(_, files)| files.clone()).unwrap_or_default()
    }

    /// `directoryOf` and `attachDropTarget` — the folder something is dropped into on `element`, and what to
    /// light up: a folder in the grid or the tree, or else the open one.
    fn drop_place(&self, element: &UIElement) -> Option<(PathBuf, UIElement)> {
        let grid = self.grid()?;
        if self.grid.is_ancestor_of(element) {
            let item = grid.key_at(element).and_then(|key| grid.item(&key));
            if let Some(folder) = item.filter(AssetItem::is_folder) {
                let cell = grid.cell(&folder.file)?;
                return Some((folder.file, cell));
            }
            // What was found is not in one folder.
            return (!self.is_searching()).then(|| (self.folder(), grid.scroller.clone()));
        }
        let mut rows = self.list()?.rows().into_iter();
        let (node, row) = rows.find(|(_, row)| row == element || row.is_ancestor_of(element))?;
        Some((node.key().clone(), row))
    }

    /// `isFixed` — whether a file stays where it is: a root, a folder that a mount is in, and what a pack
    /// has, or has something of. It can be copied.
    fn is_fixed(&self, file: &Path) -> bool {
        self.spelled(file)
            .is_none_or(|file| self.roots.contains(&file))
            || self.files.holds_packed(file)
            || self.files.mounts.holds_mount(file)
    }

    /// `canMove`.
    fn can_move(&self, file: &Path, folder: &Path) -> bool {
        file.parent() != Some(folder) && !is_descendant(folder, file) && !self.is_fixed(file)
    }

    /// `acceptsDrop`.
    fn accepts(&self, drag: &Drag, folder: &Path) -> bool {
        let files = self.files_of(drag);
        if files.is_empty() {
            return self.handler_for(drag, folder).is_some();
        }
        files.iter().any(|file| self.can_move(file, folder))
    }

    fn handler_for(&self, drag: &Drag, folder: &Path) -> Option<Rc<dyn DropHandler>> {
        let handlers = self.drop_handlers.borrow().clone();
        let mut handlers = handlers.into_iter();
        handlers.find(|handler| handler.accepts(drag, folder))
    }

    fn on_drag_over(&self, event: &mut UIEvent) {
        let place = self.drop_place(&event.target).zip(event.drag.as_ref());
        let place = place.filter(|((folder, _), drag)| self.accepts(drag, folder));
        match place {
            Some(((_, element), _)) => {
                element.add_child(&self.drop_light);
            }
            None => {
                self.drop_light.remove_self();
            }
        }
    }

    fn on_drop(&self, event: &mut UIEvent) {
        self.drop_light.remove_self();
        let place = self.drop_place(&event.target).zip(event.drag.clone());
        let Some(((folder, _), drag)) =
            place.filter(|((folder, _), drag)| self.accepts(drag, folder))
        else {
            return;
        };
        event.stop_propagation();
        let files = self.files_of(&drag);
        if !files.is_empty() {
            self.move_files(&files, &folder);
        } else if let Some(handler) = self.handler_for(&drag, &folder) {
            handler.put(&drag, &folder);
            self.on_files_changed();
        }
    }

    // ---- events ----

    fn on_grid(&self, event: GridEvent<PathBuf>) {
        match event {
            GridEvent::Changed => self.show_info(),
            // How large the cells are is only until the browser is gone.
            GridEvent::Picked(_) | GridEvent::Resized { .. } => {}
            GridEvent::Opened(file) => self.activate(&file),
            GridEvent::Menu { on, at } => {
                open_menu(&self.kit, &self.grid, self.menu(on.as_deref()), at);
            }
            GridEvent::Delete => {
                self.delete(&self.selected());
            }
            GridEvent::Rename(file) => {
                self.rename(&file);
            }
        }
    }

    /// `onValidateCommand` and `onExecuteCommand`.
    fn on_command(&self, event: &mut UIEvent) {
        let selected = self.selected();
        let has_any = !selected.is_empty();
        let command = event.command.as_deref().unwrap_or_default();
        let can = match command {
            _ if self.is_searching() => false,
            "copy" | "duplicate" => has_any,
            "cut" => has_any && !selected.iter().any(|file| self.is_fixed(file)),
            "paste" => self.can_paste(),
            _ => false,
        };
        if !can {
            return;
        }
        if event.kind == EventKind::ExecuteCommand {
            match command {
                "copy" => self.copy(&selected, false),
                "cut" => self.copy(&selected, true),
                "duplicate" => self.duplicate(&selected),
                _ => self.paste_into(&self.folder()),
            }
        }
        event.stop_propagation();
    }

    /// `attachDragSource`, for a row of the tree.
    fn on_tree_row(&self, own: &UIElement, node: &FileNode, row: &UIElement) {
        let press = |button: i32, file: PathBuf| {
            method(own, move |own: &Self, event: &mut UIEvent| {
                let pressed = (event.button == button).then(|| file.clone());
                own.pressed.replace(pressed);
            })
        };
        row.on(EventKind::MouseDown, press(0, node.key().clone()));
        // No button has this number, so nothing is pressed then.
        row.on(EventKind::MouseUp, press(i32::MIN, node.key().clone()));
        row.on_capture(
            EventKind::MouseLeave,
            method(own, |own: &Self, event| {
                if event.current.is_self_or_child_hovered() {
                    return;
                }
                if let Some(file) = own.pressed.take() {
                    let drag = dragged(DraggedAssets(vec![file]), icon("folder"));
                    event.current.start_drag(drag);
                }
            }),
        );
    }

    fn make_toolbar(&self, own: &UIElement) -> UIElement {
        let bar = toolbar(&self.kit, &self.field, "editor.assets.search");
        bar.add_class("__asset-browser_toolbar__");
        type Run = fn(&AssetBrowser, Vec2);
        let show = |place: Option<&UIElement>, name: &str, tip: &str, run: Run| {
            let run = weakly(own, run);
            let button = tool(&self.kit, name, tip, move |button| run(below(button)));
            let at = bar.children().len() - 1;
            match place {
                Some(place) => {
                    place.add_child(&button);
                    bar.add_child_at(place, at);
                }
                None => {
                    bar.add_child_at(&button, at);
                }
            }
        };
        show(None, "folder", "ldlib.gui.tips.open_folder", |own, _| {
            own.show_outside(&own.folder());
        });
        show(
            Some(&self.all_tool),
            "eye_off",
            "editor.assets.show_all_files",
            |own, _| {
                let filter = own.filter();
                own.set_filter(AssetFilter {
                    shows_all: !filter.shows_all,
                    ..filter
                });
            },
        );
        show(None, "sort", "editor.assets.sort", |own, at| {
            open_menu(&own.kit, &own.grid, own.sort_menu(), at);
        });
        show(
            Some(&self.filter_tool),
            "filter",
            "editor.assets.filter",
            |own, at| own.open_filter_menu(at),
        );
        show(
            Some(&self.scope_tool),
            "local",
            "editor.assets.search_scope",
            |own, _| own.set_global(!own.is_global()),
        );
        bar
    }
}

impl Widget for AssetBrowser {
    fn element_name(&self) -> &str {
        "asset-browser"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.add_class("__asset-browser__");
        let layout = element.layout();
        layout.height(FULL).flex(Some(1.0));
        layout.flex_direction(FlexDirection::Row);

        let left = self.kit.part("__asset-browser_tree-pane__");
        left.layout().width(FULL).height(FULL).padding_right(3.0);
        left.add_child(&self.tree_view);
        let right = self.kit.part("__asset-browser_content-pane__");
        right.layout().width(FULL).height(FULL);
        right.add_child(&self.make_toolbar(element));
        right.add_child(&self.crumbs);
        right.add_child(&self.grid);
        if let Some(split) = self.split.widget::<SplitView>() {
            split.set_first(&left).set_second(&right);
            split.set_percentage(20.0);
        }
        element.add_child(&self.split);

        if let Some(list) = self.list() {
            let open = weakly(element, |own: &Self, folder: PathBuf| {
                own.open(&folder);
            });
            list.on_select(move |nodes| {
                if let Some(node) = nodes.first() {
                    open(node.key().clone());
                }
            });
            let own = element.downgrade();
            list.on_row(move |node, row| {
                if let Some(own) = own.upgrade()
                    && let Some(browser) = own.widget::<Self>()
                {
                    browser.on_tree_row(&own, node, row);
                }
            });
        }
        self.tree_view.on(
            EventKind::MouseDown,
            method(element, |own: &Self, event| {
                if event.button == 1 {
                    let node = own.list().and_then(TreeList::hovered);
                    let folder = node.map_or_else(|| own.folder(), |node| node.key().clone());
                    let menu = own.folder_menu(Some(&folder));
                    open_menu(&own.kit, &own.grid, menu, event.position);
                }
            }),
        );
        if let Some(field) = self.field.widget::<TextField>() {
            let search = weakly(element, |own: &Self, text: String| own.on_query(&text));
            field.on_change(move |text| search(text.clone()));
        }
        if let Some(grid) = self.grid() {
            grid.on_event(weakly(element, Self::on_grid));
            let own = element.downgrade();
            grid.set_drag(move |files| {
                let own = own.upgrade();
                own.as_ref()?.widget::<Self>()?.make_drag(files)
            });
            if let Some(port) = grid.port() {
                for kind in [EventKind::ValidateCommand, EventKind::ExecuteCommand] {
                    port.on(kind, method(element, Self::on_command));
                }
            }
        }
        element.on(
            EventKind::Tick,
            method(element, |own: &Self, _| own.on_tick()),
        );
        element.on(EventKind::FileDrop, method(element, Self::on_files_dropped));
        element.on_capture(EventKind::DragEnter, method(element, Self::on_drag_over));
        element.on_capture(
            EventKind::DragLeave,
            method(element, |own: &Self, _| {
                own.drop_light.remove_self();
            }),
        );
        element.on(EventKind::DragPerform, method(element, Self::on_drop));
        element.on(
            EventKind::Removed,
            method(element, |own: &Self, _| {
                own.drop_light.remove_self();
                // It goes on when it is put back, as moving a view does.
                let is_running = own
                    .running
                    .borrow()
                    .as_ref()
                    .is_some_and(|own| !own.is_done);
                if is_running {
                    own.stop_search();
                    own.due.set(Some(0));
                }
            }),
        );
        self.show_tools();
        self.open(&self.roots[0]);
    }
}

/// `nameOf` — what a folder is called, and one that is only there for a mount by its namespace.
fn folder_name(files: &AssetFiles, roots: &[PathBuf], folder: &Path) -> String {
    let is_extra = roots.iter().skip(1).any(|root| root == folder);
    let mount = files.mounts.containing(folder).filter(|_| is_extra);
    mount.map_or_else(|| name_of(folder), |mount| mount.namespace.clone())
}

/// `readOnlyTooltip`.
fn read_only_tip(kit: &Toolkit, files: &AssetFiles, file: &Path) -> String {
    let source = files.source_of(file).unwrap_or_default();
    let lang = kit.game.localization();
    lang.format("editor.assets.read_only", &[&source])
}

/// `stampOf` — another one when something in a folder was added, removed or renamed. What is written into a
/// file is for the providers to see.
fn stamp_of(folder: &Path) -> Option<(SystemTime, usize)> {
    let modified = fs::metadata(folder).and_then(|data| data.modified()).ok()?;
    Some((modified, fs::read_dir(folder).ok()?.count()))
}

#[cfg(test)]
mod tests;
