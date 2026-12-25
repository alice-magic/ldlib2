//! `editor.resource` and `editor.ui.resource` — what an editor keeps for later, by kinds: colours, textures,
//! renderers, whole UIs. What there is of each, where it is, and the panel it is shown in.
//!
//! # One panel, and a description of the kind
//!
//! `ResourceProviderContainer` is 1600 lines because it holds every kind of resource there is. What it does
//! not know about one it asks through fifteen closures, which a subclass of `Resource` sets on it. Those are
//! the kind, and they are data: [`ResourceKind`]. The panel is one widget, [`ProviderPanel`], and so the
//! question whether kinds are an enum or a trait has the answer the configurator gave to it: neither. An enum
//! would be closed, and mods bring kinds of their own. A trait would be implemented by structs without a
//! field.
//!
//! Where resources are is the other way round. There are two such places and nobody adds one, so [`Provider`]
//! is one struct with a folder in it or without.
//!
//! # Data and widgets
//!
//! Of the 23 classes in `editor.resource` one is a widget, and many of the others make some. Here none is: a [`Value`]
//! is a resource, and nothing below needs an element to say what there is.
//!
//! | File | Java | |
//! |---|---|---|
//! | [`path`] | `IResourcePath` `BuiltinPath` `FilePath` `ResourceProviderType` | [`ResourcePath`] |
//! | [`kind`] | `Resource` `ColorsResource` `TexturesResource` `UIResource` `UIResourceProviderContainer` `IRendererResource` | [`ResourceKind`] |
//! | [`provider`] | `IResourceProvider` `ResourceProvider` `BuiltinResourceProvider` `FileResourceProvider` | [`Provider`] |
//! | [`library`] | `ResourceInstance` `DirectFileResourceProvider` `PackFileResourceProvider` `Resources` `ResourceGroup` | [`ResourceLibrary`], [`Resources`] |
//! | [`import`] | `ResourceFileImport` `ResourceImportContext` | [`import_files`] |
//! | | `PackResourceManager` `EditorResourceEvent` | gone, see [`library`] |
//!
//! And of the four in `editor.ui.resource`:
//!
//! | File | Java | |
//! |---|---|---|
//! | [`grid`] | `GridMarqueeSelection` `ResourceBottomBar`, and the cells of the next | [`Grid`], [`Marquee`](grid::Marquee) |
//! | [`actions`] | `ResourceProviderContainer`, what it does | [`ResourceActions`] |
//! | here | `ResourceProviderContainer`, what it shows, and `ResourceContainer` | [`ProviderPanel`], [`ResourcePanel`] |
//!
//! The big one is in three because the [asset browser](super::browser) needs two of them without the third.
//! In Java it has to take all of it, and hide what it does not want.
//!
//! # Deviations
//!
//! - A panel looks again when something in its provider changed, whoever changed it. In Java everything that
//!   adds or removes a resource puts its cell in or takes it out, too.
//! - What is in the inspector is written as it is changed. Java marks it and writes it with the next tick, if
//!   the panel still has one.
//! - The picker can be shown at any size. It is up to the caller to have the dialog remember its own.

pub mod actions;
pub mod grid;
pub mod import;
pub mod kind;
pub mod library;
pub mod path;
pub mod provider;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use glam::Vec2;
use serde_json::Value;
use taffy::{AlignItems, FlexDirection, Position};

pub use actions::{ResourceActions, ResourceHost};
pub use grid::{CellLook, Grid, GridEvent, GridItem};
pub use import::import_files;
pub use kind::{DisplayMode, Editing, ImportRule, Preset, ResourceKind};
pub use library::{
    OpenResource, ResourceEntry, ResourceGroup, ResourceLibrary, Resources, SortMode, ViewSettings,
};
pub use path::ResourcePath;
pub use provider::Provider;

use self::actions::{add_view_options, is_name_char, show_over};
use self::grid::{SELECTED, SELECTED_CLASS, tool, weakly};
use crate::configurator::core::ConfigSearch;
use crate::gui::ui::elements::container::SplitView;
use crate::gui::ui::elements::dialog::Dialog;
use crate::gui::ui::elements::file_dialog::{FileRequest, file_dialog, name_of};
use crate::gui::ui::elements::keywords::Axis;
use crate::gui::ui::elements::menu::Menu;
use crate::gui::ui::elements::scroll::ScrollerView;
use crate::gui::ui::elements::selector::Selector;
use crate::gui::ui::elements::skin::{self, icon, texture};
use crate::gui::ui::elements::text::Text;
use crate::gui::ui::elements::text_field::TextField;
use crate::gui::ui::elements::{Bindable, Own, ResourcePicked, Toolkit, method};
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::util::MenuBuilder;
use crate::gui::ui::widget::{EventKind, Plain, UIElement, UIEvent, Widget};
use crate::utils::search::ResultSink;

const FULL: Length = Length::Percent(100.0);
/// `POLL_INTERVAL` — how many ticks there are between two looks at a folder.
const POLL_INTERVAL: u32 = 20;
/// How many ticks the light stays on that shows where a file was dropped.
const FLASH_TICKS: u32 = 8;
const GRAY: i32 = 0xff66_6666_u32 as i32;

/// What is called with a resource the user clicked.
pub type OnPick = Rc<dyn Fn(&ResourcePath, &Rc<Value>)>;

/// `flashDropTarget` — lights up what files were dropped on. It can only be after: the system says nothing
/// of files while they are over the window.
pub(super) fn flash(kit: &Toolkit, element: &UIElement) {
    let light = kit.part("__drop-flash__");
    let layout = light.layout();
    layout.position_type(Position::Absolute);
    layout.left(0.0).top(0.0).width(FULL).height(FULL);
    light.set_allow_hit_test(false);
    light.style().set_background(texture(SELECTED));
    light.mark_as_internal();
    let left = Cell::new(FLASH_TICKS);
    light.on(EventKind::Tick, move |event| {
        left.set(left.get().saturating_sub(1));
        if left.get() == 0 {
            event.current.remove_self();
        }
    });
    element.add_child(&light);
}

/// Opens a menu in the UI that `owner` is in.
pub(super) fn open_menu(
    kit: &Toolkit,
    owner: &UIElement,
    menu: MenuBuilder,
    at: Vec2,
) -> Option<UIElement> {
    Menu::open(kit, &owner.ui()?, &menu.build(), at)
}

/// The place right below a button, for the menu of it.
pub(super) fn below(button: &UIElement) -> Vec2 {
    button.position() + button.size() * Vec2::Y
}

/// The row of buttons above a grid, and the field to search in.
pub(super) fn toolbar(kit: &Toolkit, field: &UIElement, tooltip: &str) -> UIElement {
    let toolbar = kit.part("__resource-toolbar__");
    let layout = toolbar.layout();
    layout.width(FULL).height(14.0).gap_all(2.0);
    layout.padding_horizontal(2.0);
    layout.flex_direction(FlexDirection::Row);
    layout.align_items(Some(AlignItems::Center));
    field.add_class("__resource-toolbar_search-field__");
    field.layout().height(14.0).flex(Some(1.0)).min_width(0.0);
    field.style().set_tooltips(vec![tooltip.to_owned()]);
    toolbar.add_child(field);
    toolbar
}

/// Entries of a menu for something that is sorted: by what, and which way.
pub(super) fn sort_entries<M: Copy + PartialEq + 'static>(
    menu: &mut MenuBuilder,
    modes: impl IntoIterator<Item = (M, &'static str)>,
    now: (M, bool),
    set: impl Fn((M, bool)) + 'static,
) {
    let set = Rc::new(set);
    let add = |menu: &mut MenuBuilder, is_on: bool, name: &str, to: (M, bool)| {
        let mark = if is_on {
            icon("check_sprite")
        } else {
            Texture::default()
        };
        let set = Rc::clone(&set);
        menu.leaf((mark, name), move || set(to));
    };
    for (mode, name) in modes {
        add(menu, mode == now.0, name, (mode, now.1));
    }
    menu.cross_line();
    add(menu, now.1, "editor.assets.sort_ascending", (now.0, true));
    add(
        menu,
        !now.1,
        "editor.assets.sort_descending",
        (now.0, false),
    );
}

// ---- one provider ----

/// A resource, as it is in a cell.
#[derive(Clone, PartialEq)]
struct ResourceItem {
    path: ResourcePath,
    name: String,
    value: Rc<Value>,
    is_packed: bool,
}

impl GridItem for ResourceItem {
    type Key = ResourcePath;

    fn key(&self) -> &ResourcePath {
        &self.path
    }

    fn name(&self) -> &str {
        &self.name
    }
}

/// `ResourceProviderContainer` — what is in one provider.
pub struct ProviderPanel {
    kit: Toolkit,
    own: Own,
    /// `searchField`, a [`TextField`].
    pub field: UIElement,
    /// `toolbar`.
    pub toolbar: UIElement,
    /// The cells, a [`Grid`].
    grid: UIElement,
    /// What can be done to them.
    pub actions: ResourceActions,
    /// `searchFilter`, in lower case.
    query: Rc<RefCell<String>>,
    /// What the grid shows: which version of the provider, and how.
    shown: Cell<Option<(u64, ViewSettings)>>,
    ticks: Cell<u32>,
    on_pick: RefCell<Option<OnPick>>,
}

impl ProviderPanel {
    /// `createResourceProviderContainer(provider)`.
    pub fn new(
        kit: &Toolkit,
        host: &Rc<dyn ResourceHost>,
        library: &Rc<ResourceLibrary>,
        provider: &Rc<Provider>,
    ) -> Self {
        let (tools, kind) = (kit.clone(), Rc::clone(&library.kind));
        let grid = Grid::new(kit, move |item: &ResourceItem| CellLook {
            is_locked: item.is_packed,
            ..CellLook::new((kind.preview)(&tools, &item.value))
        });
        let grid = kit.element(grid);
        let field = kit.element(TextField::new(kit));
        Self {
            kit: kit.clone(),
            own: Own::default(),
            toolbar: toolbar(kit, &field, "editor.resource.search"),
            field,
            actions: ResourceActions::new(kit, host, library, provider, &grid),
            grid,
            query: Rc::default(),
            shown: Cell::new(None),
            ticks: Cell::new(0),
            on_pick: RefCell::default(),
        }
    }

    fn grid(&self) -> Option<&Grid<ResourceItem>> {
        self.grid.widget()
    }

    fn view(&self) -> ViewSettings {
        self.actions.library.view()
    }

    /// `setOnResourceSelect` — called when the user clicks a resource, in place of whoever was.
    pub fn on_pick(&self, listener: impl Fn(&ResourcePath, &Rc<Value>) + 'static) -> &Self {
        self.on_pick.replace(Some(Rc::new(listener)));
        self
    }

    // ---- what is shown ----

    /// `reloadResourceContainer` — shows what is in the provider now.
    pub fn reload(&self) {
        let Some(grid) = self.grid() else {
            return;
        };
        let (view, provider) = (self.view(), &self.actions.provider);
        let mut items: Vec<_> = provider
            .paths()
            .into_iter()
            .filter_map(|path| {
                // Whatever cannot be read is left out, and is not in there any more either.
                let value = provider.get(&path)?;
                Some(ResourceItem {
                    name: provider.name_of(&path).to_owned(),
                    is_packed: provider.stamp(&path).is_some_and(|stamp| stamp.is_packed),
                    value,
                    path,
                })
            })
            .collect();
        let stamp = |item: &ResourceItem| provider.stamp(&item.path);
        match view.sort {
            SortMode::Default => {}
            SortMode::Name => items.sort_by_cached_key(|item| item.name.to_lowercase()),
            SortMode::Modified => {
                items.sort_by_cached_key(|item| stamp(item).map(|stamp| stamp.modified));
            }
            SortMode::Size => items.sort_by_cached_key(|item| stamp(item).map(|stamp| stamp.size)),
        }
        if !view.is_ascending {
            items.reverse();
        }
        self.shown.set(Some((provider.version(), view)));
        grid.set_look(view.is_list, view.cell_width);
        grid.show(items);
    }

    /// `screenTick`.
    fn on_tick(&self) {
        self.ticks.set(self.ticks.get() + 1);
        if self.ticks.get() >= POLL_INTERVAL {
            self.ticks.set(0);
            self.actions.provider.refresh();
        }
        if self.shown.get() != Some((self.actions.provider.version(), self.view())) {
            self.reload();
        }
    }

    /// The resources that can be seen, in order.
    pub fn paths(&self) -> Vec<ResourcePath> {
        self.grid().map(Grid::order).unwrap_or_default()
    }

    /// `getSelectedResources`.
    pub fn selected(&self) -> Vec<ResourcePath> {
        self.grid().map(Grid::selected).unwrap_or_default()
    }

    /// `setSelectedResources(paths, false)`.
    pub fn select(&self, paths: impl IntoIterator<Item = ResourcePath>) {
        if let Some(grid) = self.grid() {
            grid.select_all_of(paths);
        }
    }

    /// `getSearchText`.
    pub fn search_text(&self) -> String {
        let field = self.field.widget::<TextField>();
        field.map(TextField::raw_text).unwrap_or_default()
    }

    /// `setSearchText`.
    pub fn set_search_text(&self, text: &str) {
        if let Some(field) = self.field.widget::<TextField>() {
            field.set_value(text.to_owned(), true);
        }
    }

    fn on_search(&self, text: &str) {
        self.query.replace(text.trim().to_lowercase());
        let query = self.query.borrow().clone();
        if let Some(grid) = self.grid() {
            grid.set_filter(move |item| item.name.to_lowercase().contains(&query));
        }
    }

    /// `locateResource` — selects a resource and scrolls to it, and ends the search if that hides it. False
    /// when it is not in here.
    pub fn locate(&self, path: &ResourcePath, notify: bool) -> bool {
        self.reveal(std::slice::from_ref(path));
        let is_there = self.selected() == [path.clone()];
        if is_there && notify {
            self.tell_picked(path);
        }
        is_there
    }

    /// `revealIfFiltered` and `setSelectedResources`, for some that were just made.
    fn reveal(&self, paths: &[ResourcePath]) {
        self.reload();
        let Some(grid) = self.grid() else {
            return;
        };
        let shown = grid.order();
        let is_hidden = |path: &ResourcePath| grid.item(path).is_some() && !shown.contains(path);
        if paths.iter().any(is_hidden) {
            self.set_search_text("");
        }
        grid.select_all_of(paths.iter().cloned());
        if let Some(path) = paths.last() {
            grid.scroll_to(path);
        }
    }

    fn tell_picked(&self, path: &ResourcePath) {
        let listener = self.on_pick.borrow().clone();
        let value = self.actions.provider.get(path);
        if let (Some(listener), Some(value)) = (listener, value) {
            listener(path, &value);
        }
    }

    // ---- what the user does ----

    fn on_grid(&self, event: GridEvent<ResourcePath>) {
        match event {
            GridEvent::Changed => self.update_info(),
            GridEvent::Picked(path) => self.tell_picked(&path),
            GridEvent::Opened(path) => {
                self.actions.open(&path);
            }
            GridEvent::Menu { at, .. } => {
                open_menu(&self.kit, &self.grid, self.menu(), at);
            }
            GridEvent::Delete => {
                self.actions.ask_remove(&self.selected(), self.reloading());
            }
            GridEvent::Rename(path) => {
                self.start_renaming(&path);
            }
            GridEvent::Resized { is_done } => {
                let width = self.grid().map_or(0, |grid| grid.look().1);
                self.set_view(ViewSettings {
                    cell_width: width,
                    ..self.view()
                });
                if is_done {
                    self.save_view();
                }
            }
        }
    }

    /// For after a question: shows what came of it.
    fn reloading(&self) -> impl Fn() + 'static {
        let own = self.own.get().map(|own| own.downgrade());
        move || {
            let own = own.as_ref().and_then(|own| own.upgrade());
            if let Some(own) = own.as_ref().and_then(UIElement::widget::<Self>) {
                own.reload();
            }
        }
    }

    /// `updateBottomBar`.
    fn update_info(&self) {
        let info = match &self.selected()[..] {
            [] => String::new(),
            [path] => path.to_string(),
            several => {
                let lang = self.kit.game.localization();
                lang.format("editor.resource.selected_count", &[&several.len()])
            }
        };
        if let Some(grid) = self.grid() {
            grid.set_info(info);
        }
    }

    fn set_view(&self, view: ViewSettings) {
        self.actions.library.set_view(view);
        self.reload();
    }

    fn save_view(&self) {
        // Java logs a warning. Until the game ends it is remembered all the same.
        let _ = self.actions.library.save_settings();
    }

    fn change_view(&self, view: ViewSettings) {
        self.set_view(view);
        self.save_view();
    }

    /// `renameResource` — in its cell. False for one that cannot be.
    pub fn start_renaming(&self, path: &ResourcePath) -> bool {
        let (Some(grid), Some(own)) = (self.grid(), self.own.get()) else {
            return false;
        };
        if !self.actions.provider.is_writable(path) {
            return false;
        }
        let from = path.clone();
        let done = weakly(&own, move |own: &Self, name: String| {
            if let Some(to) = own.actions.rename(&from, &name) {
                own.reveal(&[to]);
            }
        });
        let name = self.actions.provider.name_of(path).to_owned();
        grid.rename(path, &name, is_name_char, move |name| done(name.to_owned()))
    }

    /// `getMenu` — for what is selected.
    pub fn menu(&self) -> MenuBuilder {
        let mut menu = MenuBuilder::default();
        let (Some(own), view) = (self.own.get(), self.view()) else {
            return menu;
        };
        add_view_options(
            &mut menu,
            &own,
            (view.is_list, view.cell_width),
            |own: &Self, (is_list, cell_width)| {
                own.change_view(ViewSettings {
                    is_list,
                    cell_width,
                    ..own.view()
                });
            },
        );
        menu.cross_line();
        let selected = self.selected();
        let entry = |run: fn(&Self, Vec<ResourcePath>)| {
            let (run, selected) = (weakly(&own, run), selected.clone());
            move || run(selected.clone())
        };
        let writable = self.actions.removable(&selected);
        if !selected.is_empty() {
            menu.leaf(
                "ldlib.gui.editor.menu.copy_path",
                entry(|own, paths| own.actions.copy_paths(&paths)),
            );
        }
        if let [path] = &selected[..] {
            if self.actions.can_open(path) {
                // The same thing, called what it is: one that is read-only can only be looked at.
                let name = if writable.is_empty() {
                    "ldlib.gui.editor.menu.view"
                } else {
                    "ldlib.gui.editor.menu.edit"
                };
                menu.leaf(
                    (icon("edit_file"), name),
                    entry(|own, paths| {
                        own.actions.open(&paths[0]);
                    }),
                );
            }
            if !writable.is_empty() {
                menu.leaf(
                    "ldlib.gui.editor.menu.rename",
                    entry(|own, paths| {
                        own.start_renaming(&paths[0]);
                    }),
                );
            }
        }
        menu.cross_line();
        if !selected.is_empty() {
            menu.leaf(
                (icon("copy"), "ldlib.gui.editor.menu.copy"),
                entry(|own, paths| own.ask_copy(&paths)),
            );
        }
        let added = weakly(&own, |own: &Self, path: ResourcePath| own.reveal(&[path]));
        self.actions
            .add_presets(&mut menu, move |path| added(path.clone()));
        if !writable.is_empty() {
            menu.leaf(
                (icon("remove_file"), "ldlib.gui.editor.menu.remove"),
                entry(|own, paths| {
                    own.actions.ask_remove(&paths, own.reloading());
                }),
            );
        }
        if let [path] = &selected[..] {
            self.actions.add_kind_entries(&mut menu, path);
        }
        menu
    }

    fn ask_copy(&self, paths: &[ResourcePath]) {
        if let Some(own) = self.own.get() {
            let done = weakly(&own, |own: &Self, copies: Vec<_>| own.reveal(&copies));
            self.actions.ask_copy(paths, done);
        }
    }

    /// `createSortMenu`.
    pub fn sort_menu(&self) -> MenuBuilder {
        let mut menu = MenuBuilder::default();
        let Some(own) = self.own.get() else {
            return menu;
        };
        let is_folder = self.actions.provider.directory().is_some();
        let modes = SortMode::ALL.into_iter();
        let modes = modes.filter(|mode| is_folder || !mode.is_of_files());
        let view = self.view();
        let set = weakly(&own, |own: &Self, (sort, is_ascending)| {
            own.change_view(ViewSettings {
                sort,
                is_ascending,
                ..own.view()
            });
        });
        let modes = modes.map(|mode| (mode, mode.key()));
        sort_entries(&mut menu, modes, (view.sort, view.is_ascending), set);
        menu
    }

    /// `onFilesDropped`.
    fn on_files_dropped(&self, event: &mut UIEvent) {
        let kind = &self.actions.library.kind;
        let files = event.dropped_files.iter();
        let files: Vec<_> = files
            .filter(|file| kind.can_import(file))
            .cloned()
            .collect();
        if files.is_empty() {
            return;
        }
        event.stop_propagation();
        if !self.actions.provider.can_add() {
            let (title, info) = (
                "editor.resource.import_failed",
                "editor.resource.import_read_only",
            );
            let notice = Dialog::notice(&self.kit, title, info);
            show_over(&event.current.downgrade(), &notice);
            return;
        }
        flash(&self.kit, &self.grid);
        self.import(files);
    }

    /// `importFiles`.
    pub fn import(&self, files: Vec<PathBuf>) {
        let Some(own) = self.own.get() else {
            return;
        };
        let imported = weakly(&own, |own: &Self, (name, value): (String, Value)| {
            if let Some(path) = own.actions.add(value, &name) {
                own.reveal(&[path]);
            }
        });
        let library = &self.actions.library;
        import_files(
            &self.kit,
            &self.grid,
            &library.kind,
            &library.files,
            files,
            Rc::new(move |name, value| imported((name.to_owned(), value))),
        );
    }
}

impl Widget for ProviderPanel {
    fn element_name(&self) -> &str {
        "resource-provider"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.layout().width(FULL).flex(Some(1.0));
        let sort = weakly(element, |own: &Self, at| {
            open_menu(&own.kit, &own.grid, own.sort_menu(), at);
        });
        let sort = tool(&self.kit, "sort", "editor.assets.sort", move |button| {
            sort(below(button));
        });
        self.toolbar.add_child_at(&sort, 0);
        element.add_child(&self.toolbar);
        element.add_child(&self.grid);
        if let Some(field) = self.field.widget::<TextField>() {
            let search = weakly(element, |own: &Self, text: String| own.on_search(&text));
            field.on_change(move |text| search(text.clone()));
        }
        if let Some(grid) = self.grid() {
            grid.on_event(weakly(element, Self::on_grid));
            let (provider, kind) = (
                Rc::clone(&self.actions.provider),
                Rc::clone(&self.actions.library.kind),
            );
            grid.set_drag(move |paths| {
                // Java drags the one that is under the pointer, whatever else is selected.
                let path = paths.last()?;
                let payload = (kind.payload)(path, &*provider.get(path)?);
                Some(dragged(payload, kind.icon.clone()))
            });
        }
        element.on(
            EventKind::Tick,
            method(element, |own: &Self, _| own.on_tick()),
        );
        element.on(EventKind::FileDrop, method(element, Self::on_files_dropped));
        self.reload();
    }
}

/// A drag with a picture of what it is about.
pub(super) fn dragged(
    payload: impl std::any::Any,
    picture: Texture,
) -> crate::gui::ui::widget::Drag {
    crate::gui::ui::widget::Drag::new(payload, picture).sized(Vec2::splat(20.0))
}

// ---- all providers of a kind ----

struct ProviderRow {
    provider: Rc<Provider>,
    element: UIElement,
}

/// `ResourceContainer` — the providers of a kind on the left, and what is in one of them on the right.
pub struct ResourcePanel {
    kit: Toolkit,
    own: Own,
    host: Rc<dyn ResourceHost>,
    /// `resourceInstance`.
    pub library: Rc<ResourceLibrary>,
    /// `splitView`, a [`SplitView`].
    pub split: UIElement,
    /// `providerList`, a [`ScrollerView`].
    pub list: UIElement,
    /// `providerContainer`.
    pub place: UIElement,
    /// `providerToggles`.
    rows: RefCell<Vec<ProviderRow>>,
    /// `selectedProvider` and `selectedProviderContainer`.
    selected: RefCell<Option<(Rc<Provider>, UIElement)>>,
    version: Cell<Option<u64>>,
    on_pick: RefCell<Option<OnPick>>,
}

impl ResourcePanel {
    /// `new ResourceContainer(resourceInstance, editor)`.
    pub fn new(kit: &Toolkit, host: &Rc<dyn ResourceHost>, library: &Rc<ResourceLibrary>) -> Self {
        let list = kit.element(ScrollerView::new(kit));
        list.layout().width(FULL).height(FULL);
        let place = kit.element(Plain);
        place.layout().width(FULL).height(FULL);
        let split = kit.element(SplitView::new(kit, Axis::Horizontal));
        if let Some(split) = split.widget::<SplitView>() {
            split.set_first(&list).set_second(&place);
            split.set_percentage(13.0);
        }
        Self {
            kit: kit.clone(),
            own: Own::default(),
            host: Rc::clone(host),
            library: Rc::clone(library),
            split,
            list,
            place,
            rows: RefCell::default(),
            selected: RefCell::default(),
            version: Cell::new(None),
            on_pick: RefCell::default(),
        }
    }

    /// `setOnResourceSelect`.
    pub fn on_pick(&self, listener: impl Fn(&ResourcePath, &Rc<Value>) + 'static) -> &Self {
        self.on_pick.replace(Some(Rc::new(listener)));
        self
    }

    /// `getSelectedProvider`.
    pub fn provider(&self) -> Option<Rc<Provider>> {
        let selected = self.selected.borrow();
        selected.as_ref().map(|(provider, _)| Rc::clone(provider))
    }

    /// `getSelectedProviderContainer`, a [`ProviderPanel`]. Another one for every provider.
    pub fn panel(&self) -> Option<UIElement> {
        let selected = self.selected.borrow();
        selected.as_ref().map(|(_, panel)| panel.clone())
    }

    /// `loadResource` — lists the providers there are now. The one that was selected stays so, and without
    /// it the first is.
    pub fn reload(&self) {
        let (Some(own), Some(view)) = (self.own.get(), self.list.widget::<ScrollerView>()) else {
            return;
        };
        self.version.set(Some(self.library.version()));
        view.container.clear_children();
        let mut rows = Vec::new();
        let providers = self.library.providers();
        for (index, provider) in providers.iter().enumerate() {
            if index == self.library.built_in_count() {
                view.container.add_child(&self.line());
            }
            let element = self.row(&own, provider);
            view.container.add_child(&element);
            rows.push(ProviderRow {
                provider: Rc::clone(provider),
                element,
            });
        }
        self.rows.replace(rows);
        let selected = self.provider();
        let is_there = |own: &Rc<Provider>| providers.iter().any(|other| Rc::ptr_eq(own, other));
        let selected = selected.filter(is_there);
        self.select(selected.as_ref().or(providers.first()));
        self.repaint();
    }

    /// Between what is always there and what the user added.
    fn line(&self) -> UIElement {
        let line = self.kit.element(Plain);
        let layout = line.layout();
        layout.width(Length::Percent(95.0)).height(1.0);
        layout.margin_vertical(1.0);
        layout.align_self(Some(AlignItems::Center));
        line.style().set_background(texture(skin::T_WHITE));
        line
    }

    /// `createProviderToggle`.
    fn row(&self, own: &UIElement, provider: &Rc<Provider>) -> UIElement {
        let name = provider.shown_name(&self.kit.game.localization());
        let row = self.kit.icon_row(Some(provider.icon()), name);
        let layout = row.layout();
        layout.width(FULL).height(12.0).padding_right(2.0);
        layout.align_items(Some(AlignItems::Center));
        layout.flex(None);
        if let Some(folder) = provider.directory() {
            let (game, folder) = (Rc::clone(&self.kit.game), folder.to_owned());
            let tooltip = "ldlib.gui.tips.open_folder";
            row.add_child(&tool(&self.kit, "folder", tooltip, move |_| {
                // One without anything in it need not be there.
                if folder.is_dir() || std::fs::create_dir_all(&folder).is_ok() {
                    game.open_folder(&folder);
                }
            }));
        }
        let provider = Rc::clone(provider);
        let select = weakly(own, move |own: &Self, ()| own.select(Some(&provider)));
        row.on(EventKind::MouseDown, move |event| {
            if event.button == 0 {
                select(());
            }
        });
        row
    }

    fn repaint(&self) {
        let selected = self.provider();
        for row in &*self.rows.borrow() {
            let is_it = selected
                .as_ref()
                .is_some_and(|own| Rc::ptr_eq(own, &row.provider));
            if is_it {
                row.element.add_class(SELECTED_CLASS);
                row.element.style().set_overlay(texture(SELECTED));
            } else {
                row.element.remove_class(SELECTED_CLASS);
                row.element.style().set_overlay(Texture::default());
            }
        }
    }

    /// `selectProvider` — shows what is in another. The search goes on in there.
    pub fn select(&self, provider: Option<&Rc<Provider>>) {
        let before = self.provider();
        let is_same = match (&before, provider) {
            (Some(before), Some(provider)) => Rc::ptr_eq(before, provider),
            (None, None) => true,
            _ => false,
        };
        if is_same {
            return;
        }
        let panel = self.panel();
        let panel = panel.as_ref().and_then(UIElement::widget::<ProviderPanel>);
        let search = panel.map(ProviderPanel::search_text).unwrap_or_default();
        self.place.clear_children();
        self.selected.take();
        if let (Some(provider), Some(own)) = (provider, self.own.get()) {
            let panel = ProviderPanel::new(&self.kit, &self.host, &self.library, provider);
            let panel = self.kit.element(panel);
            if let Some(panel) = panel.widget::<ProviderPanel>() {
                panel.set_search_text(&search);
                let picked = weakly(&own, |own: &Self, (path, value): (_, Rc<Value>)| {
                    let listener = own.on_pick.borrow().clone();
                    if let Some(listener) = listener {
                        listener(&path, &value);
                    }
                });
                panel.on_pick(move |path, value| picked((path.clone(), Rc::clone(value))));
            }
            self.place.add_child(&panel);
            self.selected.replace(Some((Rc::clone(provider), panel)));
        }
        self.repaint();
    }

    /// `locateResource` — shows a resource in the provider that has it, or in the first that does when none
    /// is given. False when none has.
    pub fn locate(
        &self,
        provider: Option<&Rc<Provider>>,
        path: &ResourcePath,
        notify: bool,
    ) -> bool {
        let rows = self.rows.borrow();
        let row = rows.iter().find(|row| {
            let is_it = provider.is_none_or(|provider| Rc::ptr_eq(provider, &row.provider));
            is_it && row.provider.has(path)
        });
        let Some((provider, element)) =
            row.map(|row| (Rc::clone(&row.provider), row.element.clone()))
        else {
            return false;
        };
        drop(rows);
        self.select(Some(&provider));
        if let Some(view) = self.list.widget::<ScrollerView>() {
            view.scroll_to_when_laid_out(&element);
        }
        let panel = self.panel();
        let panel = panel.as_ref().and_then(UIElement::widget::<ProviderPanel>);
        panel.is_some_and(|panel| panel.locate(path, notify))
    }

    /// `createMenu` — to add a folder, and to take away one that was added.
    pub fn menu(&self) -> MenuBuilder {
        let mut menu = MenuBuilder::default();
        let Some(own) = self.own.get() else {
            return menu;
        };
        let add = weakly(&own, |own: &Self, ()| own.ask_folder());
        menu.branch("ldlib.gui.editor.menu.new", |menu| {
            menu.leaf((icon("file"), "file"), move || add(()));
        });
        let provider = self.provider();
        if let Some(provider) = provider.filter(|provider| self.library.is_custom(provider)) {
            let ask = weakly(&own, move |own: &Self, ()| own.ask_remove(&provider));
            menu.leaf(
                (icon("remove"), "ldlib.gui.editor.menu.remove"),
                move || {
                    ask(());
                },
            );
        }
        menu
    }

    /// `onCreateCustom` of the file provider.
    fn ask_folder(&self) {
        let Some(own) = self.own.get() else {
            return;
        };
        let mounts = &self.library.files.mounts;
        // The assets folder, and beside it that of each mount by the name of its namespace.
        let mut roots = vec![mounts.game().join("ldlib2").join("assets")];
        let mounted = mounts.all().map(|mount| {
            roots.push(mount.directory.clone());
            (mount.directory.clone(), mount.namespace.clone())
        });
        let mounted: Vec<_> = mounted.collect();
        let request = FileRequest {
            root_name: Rc::new(move |folder| {
                let own = mounted.iter().find(|(mount, _)| mount == folder);
                own.map_or_else(|| name_of(folder), |(_, name)| name.clone())
            }),
            ..FileRequest::new(roots[0].clone(), true)
        };
        let request = FileRequest { roots, ..request };
        let picked = weakly(&own, |own: &Self, path: PathBuf| {
            let found = own.library.files.locate(&path);
            let is_file = found.is_some_and(|found| found.is_file());
            let folder = path.parent().filter(|_| is_file).unwrap_or(&path);
            // Java logs why the settings cannot be written. It is there until the game ends.
            if let Ok(Some(provider)) = own.library.add_folder(folder) {
                own.reload();
                own.select(Some(&provider));
            }
        });
        let title = "ldlib.gui.resource.add_provider";
        let files = &self.library.files;
        let dialog = file_dialog(&self.kit, files, title, request, move |path| {
            picked(path.to_owned());
        });
        if let Some(dialog) = dialog {
            show_over(&own.downgrade(), &dialog);
        }
    }

    fn ask_remove(&self, provider: &Rc<Provider>) {
        let Some(own) = self.own.get() else {
            return;
        };
        let provider = Rc::clone(provider);
        let answered = weakly(&own, move |own: &Self, is_sure: bool| {
            if is_sure {
                let _ = own.library.remove(&provider);
                own.reload();
            }
        });
        let (title, info) = (
            "ldlib.gui.resource.remove_provider",
            "editor.remove.confirm",
        );
        show_over(
            &own.downgrade(),
            &Dialog::check(&self.kit, title, info, answered),
        );
    }
}

impl Widget for ResourcePanel {
    fn element_name(&self) -> &str {
        "resource-container"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        let layout = element.layout();
        layout.height(FULL).flex(Some(1.0));
        layout.flex_direction(FlexDirection::Row);
        element.add_child(&self.split);
        self.list.on(
            EventKind::MouseDown,
            method(element, |own: &Self, event| {
                if event.button == 1 {
                    open_menu(&own.kit, &event.current, own.menu(), event.position);
                }
            }),
        );
        element.on(
            EventKind::Tick,
            method(element, |own: &Self, _| {
                if own.version.get() != Some(own.library.version()) {
                    own.reload();
                }
            }),
        );
        self.reload();
    }
}

// ---- the picker ----

/// `createSelectorDialog` — a window at a point of the UI to pick a resource in, with a search over all
/// providers. To be [shown](Dialog::show). It is what
/// [`Game::pick_resource`](crate::gui::ui::elements::Game::pick_resource) opens where there are resources.
///
/// `picked` gets every resource that is clicked, and once more what it is `now` if the user calls it off.
pub fn pick_resource(
    kit: &Toolkit,
    library: &Rc<ResourceLibrary>,
    at: Vec2,
    now: &Value,
    picked: ResourcePicked,
) -> UIElement {
    let host: Rc<dyn ResourceHost> = Rc::new(());
    let panel = kit.element(ResourcePanel::new(kit, &host, library));
    panel.layout().width(FULL).height(Length::Auto);
    let search = kit.element(Selector::search(kit));
    search.layout().width(FULL);
    let tooltip = "resource.selector.search".to_owned();
    search.style().set_tooltips(vec![tooltip]);

    let dialog = kit.element(Dialog::new(kit));
    let own = (
        dialog.widget::<Dialog>(),
        panel.widget::<ResourcePanel>(),
        search.widget::<Selector>(),
    );
    let (Some(window), Some(container), Some(selector)) = own else {
        return dialog;
    };
    if let Some(split) = container.split.widget::<SplitView>() {
        split.set_percentage(30.0);
    }
    set_up_search(kit, library, selector);
    let located = panel.downgrade();
    selector.on_change(move |path| {
        let path = path.as_str().and_then(ResourcePath::parse);
        let panel = located.upgrade();
        let panel = panel.as_ref().and_then(UIElement::widget::<ResourcePanel>);
        if let (Some(panel), Some(path)) = (panel, path) {
            panel.locate(None, &path, true);
        }
    });
    let (shown, given) = (search.downgrade(), Rc::clone(&picked));
    container.on_pick(move |path, value| {
        given((**value).clone());
        let search = shown.upgrade();
        if let Some(search) = search.as_ref().and_then(UIElement::widget::<Selector>) {
            search.set_value(path.to_string().into(), false);
        }
    });

    window.set_window(at, Vec2::new(200.0, 150.0));
    window.set_title("resource.selector.select_resource");
    let lines = kit.element(Plain);
    lines.layout().width(FULL).flex(Some(1.0)).gap_all(2.0);
    lines.add_child(&search);
    lines.add_child(&panel);
    window.content.add_child(&lines);
    // Its list is in the root, and going there is not leaving the dialog.
    window.add_external(&selector.dialog);
    window.add_confirm(|| {});
    let before = now.clone();
    window.add_button("ldlib.gui.tips.cancel", "__cancel-button__", {
        let dialog = dialog.downgrade();
        move || {
            picked(before.clone());
            let dialog = dialog.upgrade();
            if let Some(dialog) = dialog.as_ref().and_then(UIElement::widget::<Dialog>) {
                dialog.close();
            }
        }
    });

    // A texture that stands for a resource says which. Anything else may be one by what it is.
    let texture = now.as_str().and_then(Texture::parse);
    let path = texture.as_ref().and_then(ResourcePath::of_texture);
    let path = path.or_else(|| Some(library.find(now)?.path));
    if let Some(path) = path.filter(|path| container.locate(None, path, false)) {
        selector.set_value(path.to_string().into(), false);
    }
    dialog
}

/// `createSelectorSearchComponent` — has a selector find resources by what they are called or where they are.
/// Its value is the path of one.
fn set_up_search(kit: &Toolkit, library: &Rc<ResourceLibrary>, selector: &Selector) {
    // The search is on a thread, and gets a list of what there was when it began.
    let list = |library: &ResourceLibrary| -> Vec<(String, String)> {
        let entries = library.entries().into_iter();
        let entries = entries.map(|entry| {
            let words = format!("{}\n{}", entry.name(), entry.path.path());
            (words.to_lowercase(), entry.path.to_string())
        });
        entries.collect()
    };
    let snapshot = Arc::new(Mutex::new(list(library)));
    let searched = Arc::clone(&snapshot);
    let find = move |word: &str, results: &ResultSink<'_, Value>| {
        let word = word.trim().to_lowercase();
        let all = searched
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for (_, path) in all.into_iter().filter(|(words, _)| words.contains(&word)) {
            if !results.accept(path.into()) {
                return;
            }
        }
    };
    let entry = {
        let library = Rc::clone(library);
        move |path: &Value| {
            let path = ResourcePath::parse(path.as_str()?)?;
            let provider = library.providers().into_iter().find(|own| own.has(&path))?;
            Some(ResourceEntry { provider, path })
        }
    };
    let named = entry.clone();
    selector.set_search(ConfigSearch {
        search: Arc::new(find),
        default: Value::Null,
        result_text: Rc::new(move |path| {
            named(path).map_or_else(String::new, |entry| entry.name().to_owned())
        }),
    });
    let rows = kit.clone();
    selector.set_row(move |path| {
        let Some(entry) = entry(path) else {
            return rows.text_row("---");
        };
        let place = entry.provider.shown_name(&rows.game.localization());
        let mut text = Text::literal(entry.name());
        for part in [Text::literal(" ("), place, Text::literal(")")] {
            text.0.extend(part.colored(GRAY).0);
        }
        rows.icon_row(Some(entry.provider.icon()), text)
    });
    if let Some(search) = &selector.search {
        let library = Rc::clone(library);
        search.field.on(EventKind::Focus, move |_| {
            let now = list(&library);
            *snapshot.lock().unwrap_or_else(PoisonError::into_inner) = now;
        });
    }
}

#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod tests;
