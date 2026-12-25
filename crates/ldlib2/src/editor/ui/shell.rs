//! `Editor` — a bar at the top, a dock of views, and the project that is open.
//!
//! In Java it is an abstract class of 1359 lines to be extended. What a subclass changes is here either in
//! the [`EditorOptions`] it is made with, or added to one that is there:
//!
//! | Overridden in Java | Here |
//! |---|---|
//! | `createNewEditorInstance` | what an [`EditorWindow`] is made with |
//! | `initMenus`, `addProjectProvider` | [`Editor::add_menu`], [`EditorOptions::project_types`] |
//! | `initEditorSettings`, `createSettings` | [`Editor::settings`], with [`register`](EditorSettings::register) |
//! | `initKeymap` | [`Editor::keymap`] |
//! | `onPrepare…View`, the splits in the constructor | [`Editor::add_view`], [`EditorOptions::layout`] |
//! | `IProject.onLoad(editor)`, `onClosed(editor)` | [`Editor::on_project`], next to what the [`Project`] itself is told |
//!
//! Where the views are is a [`Dock`], and about a third of the class was that: capturing a layout, applying
//! one, finding the windows it names again. It is [`Editor::layout`] and [`Editor::apply_layout`], of a few
//! lines each.
//!
//! What follows a dialog is a closure that is given the editor, for the dialog must not hold it.
//!
//! # Deviations
//!
//! - Outside of a UI there is nobody to ask, and a project that would have to be asked about stays open.
//! - An editor that was closed has no layout to put the next project's views into. Java forgets it when a
//!   project is opened, and until then goes by the last.
//! - The settings are read before old ones are carried over, and only then applied. So they are clean.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::Vec2;
use serde_json::Value;
use taffy::{AlignItems, FlexDirection};

use super::area::DockArea;
use super::dock::{BOTTOM, CENTER, Dock, LayoutNode, NodeId, Pane, Place, RIGHT};
use super::floating::{Placement, take_named};
use super::history_view::{HistoryView, record_into};
use super::menu::MenuTab;
use super::resource_view::{Browser, ResourceView, TabLayout};
use super::store::{EditorStore, SavedLayout};
use super::window::{EditorHost, EditorWindow};
use super::{View, ViewId, Views};
use crate::configurator::core::{EditAction, RecordAction};
use crate::configurator::ui::maker;
use crate::editor::keymap::{
    Bindings, EditorAction, KeyChord, KeyContext, Keymap, KeymapContext, actions, categories,
};
use crate::editor::project::{Project, ProjectType};
use crate::editor::settings::EditorSettings;
use crate::editor::settings::pages::{
    AppearanceHost, AppearanceSettings, BehaviorSettings, KeymapSettings,
};
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::dialog::Dialog;
use crate::gui::ui::elements::edit::keys;
use crate::gui::ui::elements::file_dialog::{FileRequest, file_dialog, suffix_filter};
use crate::gui::ui::elements::inspector::Inspector;
use crate::gui::ui::elements::keywords::{Horizontal, TextWrap, Vertical};
use crate::gui::ui::elements::menu::Menu;
use crate::gui::ui::elements::skin::{self, icon, texture};
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::{Own, Toolkit, method};
use crate::gui::ui::style::engine::Stylesheet;
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::util::MenuBuilder;
use crate::gui::ui::widget::{EventKind, ModularUI, UIElement, UIEvent, WeakUIElement, Widget};
use crate::utils::data::CompoundTag;

const FULL: Length = Length::Percent(100.0);
/// `SETTINGS_WIDTH` and `SETTINGS_HEIGHT` — the dialog, when it opens.
const SETTINGS_SIZE: Vec2 = Vec2::new(350.0, 260.0);
/// `Dialog.showNotification(…, 2)`, in seconds.
const NOTICE: f32 = 2.0;

const SAVE_FAILED: &str = "ldlib.gui.editor.menu.save_failed";

/// What an editor is made with.
#[derive(Clone)]
pub struct EditorOptions {
    /// `getClass().getName()` — which kind of editor it is. Those of one kind share the strip of their
    /// resources.
    pub name: String,
    /// Where it remembers things, and the files of the game.
    pub store: EditorStore,
    /// What has the windows.
    pub host: Rc<dyn EditorHost>,
    /// `FileMenu.projectTypes` — what it can open.
    pub project_types: Vec<Rc<dyn ProjectType>>,
    /// `new AssetBrowser(editor)`. An element is in one place, so another editor has another.
    pub browser: Rc<dyn Browser>,
    /// How it is split before anything is remembered.
    pub layout: LayoutNode,
}

impl EditorOptions {
    /// Of an editor that opens nothing yet, without a host or a browser.
    pub fn new(name: &str, store: EditorStore) -> Self {
        Self {
            name: name.to_owned(),
            store,
            host: Rc::new(()),
            project_types: Vec::new(),
            browser: Rc::new(()),
            layout: LayoutNode::editor(),
        }
    }
}

/// `currentProject` and `currentProjectFile`.
#[derive(Clone)]
pub struct OpenProject {
    /// `getProjectType`.
    pub kind: Rc<dyn ProjectType>,
    /// The project.
    pub project: Rc<RefCell<Box<dyn Project>>>,
    /// Where it is saved, once it is.
    pub file: Option<PathBuf>,
}

/// What [`Editor::on_project`] hears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectEvent {
    /// `onLoad` — it is open. The place to add its views and its resources: the layout that was saved for its
    /// type is applied after this, and finds them.
    Opened,
    /// `onClosed` — it is about to go, and is still there. The place to take them away.
    Closed,
}

/// `Runnable onFinish` — what comes after something that may have to be asked about.
pub type Then = Rc<dyn Fn(&Editor)>;
type ProjectListener = Rc<dyn Fn(&Editor, &OpenProject, ProjectEvent)>;

/// `Editor`. A widget.
pub struct Editor {
    pub(super) kit: Toolkit,
    pub(super) own: Own,
    pub(super) options: EditorOptions,
    pub(super) host: Rc<dyn EditorHost>,
    /// `top` — the bar.
    pub top: UIElement,
    /// `icon`.
    pub icon: UIElement,
    /// `menuContainer`.
    pub menus: UIElement,
    /// `topPlaceholder` — what is left of the bar. The window is moved by it.
    pub title_space: UIElement,
    /// `buttonContainer`.
    pub buttons: UIElement,
    /// `closeButton`.
    pub close_button: UIElement,
    /// `mainView` and `rootWindow`, a [`DockArea`].
    pub area: UIElement,
    /// `historyView`, a [`HistoryView`].
    pub history: UIElement,
    /// `inspectorView`, an [`Inspector`]. What is edited in it is in the history.
    pub inspector: UIElement,
    /// `resourceView`, a [`ResourceView`].
    pub resources: UIElement,
    /// `fileMenu`.
    pub file_menu: Rc<MenuTab>,
    /// `viewMenu`.
    pub view_menu: Rc<MenuTab>,
    /// `keymap`.
    pub keymap: Keymap,
    /// `editorSettings`.
    pub settings: EditorSettings,
    /// `BehaviorSettings.of(editor)`.
    pub behavior: Rc<BehaviorSettings>,
    appearance: OnceCell<Rc<AppearanceSettings>>,
    pub(super) views: Rc<Views>,
    /// `viewFallbacks`.
    homes: RefCell<Vec<(ViewId, Place)>>,
    /// `savedLayout`, for views that come later.
    saved: RefCell<Option<LayoutNode>>,
    /// `activeViewContainer`.
    active: Cell<Option<NodeId>>,
    /// The windows of `FloatingViewManager`: see [`floating`](super::floating).
    pub(super) floating: RefCell<Vec<UIElement>>,
    /// `rememberedBounds` and `rememberedScales`.
    pub(super) placements: RefCell<BTreeMap<String, Placement>>,
    project: RefCell<Option<OpenProject>>,
    on_project: RefCell<Vec<ProjectListener>>,
    window: RefCell<WeakUIElement>,
}

/// A closure for a button or a menu of the editor `own` is, which it does not hold.
pub(super) fn with_editor<F: Fn(&Editor) + 'static>(
    own: &UIElement,
    run: F,
) -> impl Fn() + 'static + use<F> {
    let own = own.downgrade();
    move || {
        let own = own.upgrade();
        if let Some(editor) = own.as_ref().and_then(UIElement::widget::<Editor>) {
            run(editor);
        }
    }
}

/// A press begins another edit, for the history.
pub(super) fn end_gesture(history: &WeakUIElement) {
    let history = history.upgrade();
    if let Some(history) = history.as_ref().and_then(UIElement::widget::<HistoryView>) {
        history.end_gesture();
    }
}

/// `EditorWindow` and the host, as the page for the appearance asks for them.
struct Shown {
    host: Rc<dyn EditorHost>,
    editor: WeakUIElement,
}

impl Shown {
    fn with<R: Default>(&self, read: impl FnOnce(&EditorWindow) -> R) -> R {
        let editor = self.editor.upgrade();
        let window = editor.as_ref().and_then(UIElement::widget::<Editor>);
        let window = window.and_then(Editor::window);
        let window = window.as_ref().and_then(UIElement::widget);
        window.map(read).unwrap_or_default()
    }
}

impl AppearanceHost for Shown {
    fn stylesheets(&self) -> Vec<String> {
        self.host.stylesheets()
    }

    fn stylesheet(&self, location: &str) -> Option<Stylesheet> {
        self.host.stylesheet(location)
    }

    fn has_font(&self, id: &str) -> bool {
        self.host.has_font(id)
    }

    fn is_in_own_window(&self) -> bool {
        self.with(|window| window.os_window().is_some())
    }

    fn set_own_window(&self, is_own: bool) {
        self.with(|window| {
            if is_own {
                window.pop_out()
            } else {
                window.dock_into_game()
            }
        });
    }

    fn max_scale(&self) -> i32 {
        let os = self.with(EditorWindow::os_window);
        os.map_or_else(|| self.host.max_scale(), |os| os.max_scale())
    }

    fn set_scale(&self, scale: i32) {
        match self.with(EditorWindow::os_window) {
            Some(os) => os.set_scale(scale),
            None => self.host.set_scale(scale),
        }
    }
}

impl Editor {
    /// `new Editor()`.
    pub fn new(kit: &Toolkit, options: EditorOptions) -> Self {
        let row = |class: &str| {
            let part = kit.part(class);
            part.layout()
                .flex_direction(FlexDirection::Row)
                .gap_all(2.0);
            part
        };
        let top = row("__editor_top__");
        top.layout().width(FULL).height(15.0).padding_all(1.0);
        top.style().set_background(texture(skin::RECT_SOLID));
        let picture = kit.part("__editor_icon__");
        let layout = picture.layout();
        layout.width(11.0).height(11.0);
        layout.margin_all(1.0).margin_horizontal(5.0);
        let menus = row("__editor_top-menu-container__");
        menus.layout().height(FULL);
        let title_space = kit.part("__editor_top-placeholder__");
        title_space.layout().flex(Some(1.0)).height(FULL);
        let buttons = row("__editor_top_button-container__");
        buttons
            .layout()
            .align_items(Some(AlignItems::Center))
            .margin_right(1.0);
        let close_button = kit.element(Button::new(kit));
        close_button.add_class("__white_icon__");
        close_button.add_class("__editor_close__");
        close_button.layout().height(12.0);
        if let Some(button) = close_button.widget::<Button>() {
            button.show_text(false).add_icon(icon("window_close"), true);
        }
        buttons.add_child(&close_button);
        for part in [&picture, &menus, &title_space, &buttons] {
            top.add_child(part);
        }

        let history = kit.element(HistoryView::new(kit));
        let inspector = kit.element(Inspector::new(kit));
        if let Some(inspector) = inspector.widget::<Inspector>() {
            inspector
                .set_editor(maker())
                .on_record(record_into(&history));
        }
        // One that is broken is as if there was none. It is kept: see `EditorStore`.
        let strip = options.store.tab_layout(&options.name).unwrap_or_default();
        let (store, name) = (options.store.clone(), options.name.clone());
        let save = move |layout: &TabLayout| {
            // Until the game ends it is as the user has it all the same.
            let _ = store.save_tab_layout(&name, layout);
        };
        let resources = kit.element(ResourceView::new(kit, &options.browser, strip, save));

        let views = Rc::new(Views::default());
        let dock = Dock::from_layout(&options.layout, |_| None);
        Self {
            kit: kit.clone(),
            own: Own::default(),
            host: Rc::clone(&options.host),
            top,
            icon: picture,
            menus,
            title_space,
            buttons,
            close_button,
            area: kit.element(DockArea::new(kit, &views, dock)),
            history,
            inspector,
            resources,
            file_menu: Rc::new(MenuTab::file()),
            view_menu: Rc::new(MenuTab::view()),
            keymap: Keymap::default(),
            settings: EditorSettings::new(options.store.settings_file()),
            behavior: Rc::default(),
            appearance: OnceCell::new(),
            views,
            homes: RefCell::default(),
            saved: RefCell::default(),
            active: Cell::new(None),
            floating: RefCell::default(),
            placements: RefCell::default(),
            project: RefCell::default(),
            on_project: RefCell::default(),
            window: RefCell::default(),
            options,
        }
    }

    // ---- parts ----

    /// `getWindow` — the [`EditorWindow`] it is in, if it is in one.
    pub fn window(&self) -> Option<UIElement> {
        self.window.borrow().upgrade()
    }

    /// `_setEditorWindowInternal`.
    pub(super) fn set_window(&self, window: Option<&UIElement>) {
        let window = window.map(UIElement::downgrade);
        self.window.replace(window.unwrap_or_default());
    }

    /// `AppearanceSettings.of(editor)`.
    pub fn appearance(&self) -> Option<Rc<AppearanceSettings>> {
        self.appearance.get().cloned()
    }

    /// The largest scale of the window it is in, and whether that is one of its own.
    pub(super) fn window_scale(&self) -> (i32, bool) {
        let own = self.own.get().map(|own| own.downgrade());
        let shown = Shown {
            host: Rc::clone(&self.host),
            editor: own.unwrap_or_default(),
        };
        (shown.max_scale(), shown.is_in_own_window())
    }

    pub(super) fn dock_area(&self) -> Option<&DockArea> {
        self.area.widget()
    }

    fn history_view(&self) -> Option<&HistoryView> {
        self.history.widget()
    }

    /// `initMenus` — adds a word to the bar.
    pub fn add_menu(&self, tab: &Rc<MenuTab>) {
        if let Some(own) = self.own.get() {
            self.menus.add_child(&tab.element(&self.kit, &own));
        }
    }

    /// `openMenu` — in the UI the click came from, which for a floating window is another one. `None` when
    /// there is nothing in it.
    pub fn open_menu_in(&self, ui: &ModularUI, menu: MenuBuilder, at: Vec2) -> Option<UIElement> {
        Menu::open(&self.kit, ui, &menu.build(), at)
    }

    /// Shows a dialog over everything. False outside of a UI.
    fn show(&self, dialog: &UIElement) -> bool {
        let ui = self.own.get().and_then(|own| own.ui());
        let dialog = dialog.widget::<Dialog>();
        ui.zip(dialog)
            .is_some_and(|(ui, dialog)| dialog.show(ui.root()))
    }

    /// Says that a file could not be written, if so.
    pub(super) fn complain(&self, result: io::Result<()>) -> bool {
        if let Err(error) = &result {
            let error = Text::literal(error.to_string());
            self.show(&Dialog::notice(&self.kit, SAVE_FAILED, error));
        }
        result.is_ok()
    }

    // ---- views ----

    /// Which view is where. Those that float are in docks of their own.
    pub fn dock(&self) -> Dock {
        self.dock_area().map(DockArea::dock).unwrap_or_default()
    }

    /// Changes that.
    pub fn edit_dock<R: Default>(&self, change: impl FnOnce(&mut Dock) -> R) -> R {
        let area = self.dock_area();
        area.map(|area| area.edit(change)).unwrap_or_default()
    }

    /// The view of that id.
    pub fn view(&self, view: ViewId) -> Option<View> {
        self.views.get(view)
    }

    /// `getAllViews`, docked or floating, in the order they came.
    pub fn all_views(&self) -> Vec<ViewId> {
        self.views.ids()
    }

    /// `placeView` — adds a view, where the layout has one of its name, or else at `home`. It goes there
    /// again whenever it has to: when its window is closed, or a layout does not know it.
    pub fn add_view(&self, view: View, home: Place) -> ViewId {
        let id = self.views.add(view);
        self.homes.borrow_mut().push((id, home));
        self.place(id);
        id
    }

    /// `redockView`, and the second half of `placeView`.
    pub(super) fn place(&self, view: ViewId) {
        let home = self.home_of(view);
        let (saved, name) = (self.saved.borrow().clone(), self.views.name(view));
        self.edit_dock(|dock| {
            let seat = saved
                .zip(name)
                .and_then(|(saved, name)| dock.seat(&saved, &name));
            let pane = seat.unwrap_or_else(|| dock.at(&home));
            dock.insert(view, pane, None)
        });
    }

    fn home_of(&self, view: ViewId) -> Place {
        let homes = self.homes.borrow();
        let home = homes.iter().find(|(other, _)| *other == view);
        home.map_or_else(|| Place::new(CENTER), |(_, home)| home.clone())
    }

    /// `view.removeSelf()` — takes a view away without asking, wherever it is. False when it is gone.
    pub fn remove_view(&self, view: ViewId) -> bool {
        self.dock_back(view);
        self.edit_dock(|dock| dock.remove(view));
        self.homes.borrow_mut().retain(|(other, _)| *other != view);
        self.views.remove(view).is_some()
    }

    /// `captureLayout`.
    pub fn layout(&self) -> LayoutNode {
        self.dock().layout(|view| self.views.name(view))
    }

    /// `applyLayout` — splits the editor like that, and puts each view where one of its name was. Those it
    /// does not know go home. Views that come later go by it as well.
    pub fn apply_layout(&self, layout: &LayoutNode) {
        self.saved.replace(Some(layout.clone()));
        self.edit_dock(|dock| {
            let docked = dock.views().into_iter();
            let mut left: Vec<_> = docked
                .filter_map(|view| Some((self.views.name(view)?, view)))
                .collect();
            dock.load(layout, |name| take_named(&mut left, name));
            for (_, view) in left {
                let home = dock.at(&self.home_of(view));
                dock.insert(view, home, None);
            }
            dock.trim();
        });
    }

    // ---- the pane the user is in ----

    /// `resolveActiveViewContainer` — the pane with the focus. The focus is often in none, in a menu or in a
    /// dialog, and then it is the last that had it, or one with something to go through, first of all in the
    /// middle.
    pub fn active_pane(&self) -> Option<NodeId> {
        let area = self.dock_area()?;
        let focused = self.own.get()?.ui().and_then(|ui| ui.focused());
        let dock = area.dock();
        let known = focused.and_then(|focused| area.pane_around(&focused));
        let known = known
            .or(self.active.get())
            .filter(|pane| dock.pane(*pane).is_some());
        known.or_else(|| {
            let center = dock.pane(dock.at(&Place::new(CENTER)));
            let mut panes = center.into_iter().chain(dock.panes());
            let is_worth_it = |pane: &&Pane| !pane.is_folded() && pane.views().len() > 1;
            panes.find(is_worth_it).map(Pane::id)
        })
    }

    /// `cycleFocusedView` — brings the next tab of the pane the user is in to the front, or the one before.
    pub fn cycle_view(&self, offset: isize) -> bool {
        let Some(pane) = self.active_pane() else {
            return false;
        };
        let is_other = self.edit_dock(|dock| dock.cycle(pane, offset));
        // The next shortcut is about the pane that shows something else now.
        let element = self.dock_area().and_then(|area| area.pane(pane));
        if let Some(element) = element.filter(|_| is_other) {
            element.focus();
        }
        is_other
    }

    /// `toggleFocusedPaneMaximized`.
    pub fn toggle_pane_maximized(&self) -> bool {
        let pane = self.active_pane();
        pane.is_some_and(|pane| self.edit_dock(|dock| dock.toggle_maximized(pane)))
    }

    // ---- actions ----

    /// `command` — runs one of the commands of the UI on what has the focus.
    pub fn command(&self, command: &str) -> bool {
        let ui = self.own.get().and_then(|own| own.ui());
        ui.is_some_and(|ui| ui.dispatch_command(command))
    }

    /// `initKeymap`.
    fn add_actions(&self, own: &UIElement) {
        type Run = Rc<dyn Fn(&Editor, &KeymapContext) -> bool>;
        let action = |id: &str, category: &str, primary, secondary, run: Run| {
            let own = own.downgrade();
            EditorAction {
                category: category.to_owned(),
                defaults: Bindings { primary, secondary },
                ..EditorAction::new(id, move |context| {
                    let own = own.upgrade();
                    let editor = own.as_ref().and_then(UIElement::widget::<Self>);
                    editor.is_some_and(|editor| run(editor, context))
                })
            }
        };
        let none = KeyChord::UNBOUND;
        let letter = |letter: char| KeyChord::ctrl(letter as i32);
        let command = |id, command: &'static str, primary, secondary| {
            let run: Run = Rc::new(move |editor, _| editor.command(command));
            action(id, categories::EDIT, primary, secondary, run)
        };
        let file = |id, primary, run: fn(&Self) -> bool| {
            action(
                id,
                categories::FILE,
                primary,
                none,
                Rc::new(move |editor, _| run(editor)),
            )
        };
        let view = |id, primary, secondary, run: fn(&Self) -> bool| {
            action(
                id,
                categories::VIEW,
                primary,
                secondary,
                Rc::new(move |editor, _| run(editor)),
            )
        };
        let window = |id, key, run: fn(&EditorWindow) -> bool| {
            let run: Run = Rc::new(move |editor, _| {
                let window = editor.window();
                window
                    .as_ref()
                    .and_then(UIElement::widget::<EditorWindow>)
                    .is_some_and(run)
            });
            action(
                id,
                categories::WINDOW,
                KeyChord::ctrl(key).with_alt(),
                none,
                run,
            )
        };
        self.keymap.register_all([
            // What has the focus is asked first: a graph is saved into the project and not to a file. The
            // editor itself is the last to be.
            file(actions::SAVE, letter('S'), |editor| editor.command("save")),
            EditorAction {
                when: KeyContext::with_project(),
                ..file(actions::SAVE_AS, letter('S').with_shift(), |editor| {
                    editor.save_project_as(None);
                    true
                })
            },
            file(actions::OPEN_PROJECT, letter('O'), Self::ask_for_project),
            file(actions::SETTINGS, letter('S').with_alt(), |editor| {
                editor.open_settings().is_some()
            }),
            // Without a key: a stray one must not close the editor.
            file(actions::CLOSE_EDITOR, none, |editor| {
                editor.close();
                true
            }),
            command(actions::UNDO, "undo", letter('Z'), none),
            command(actions::REDO, "redo", letter('Y'), letter('Z').with_shift()),
            command(actions::COPY, "copy", letter('C'), none),
            command(actions::CUT, "cut", letter('X'), none),
            command(actions::PASTE, "paste", letter('V'), none),
            command(actions::DUPLICATE, "duplicate", letter('D'), none),
            command(actions::SELECT_ALL, "select-all", letter('A'), none),
            command(actions::FIND, "find", letter('F'), none),
            view(
                actions::NEXT_VIEW,
                KeyChord::ctrl(keys::PAGE_DOWN),
                KeyChord::ctrl(keys::TAB),
                |editor| editor.cycle_view(1),
            ),
            view(
                actions::PREVIOUS_VIEW,
                KeyChord::ctrl(keys::PAGE_UP),
                KeyChord::ctrl(keys::TAB).with_shift(),
                |editor| editor.cycle_view(-1),
            ),
            view(
                actions::MAXIMIZE_PANE,
                letter('M'),
                none,
                Self::toggle_pane_maximized,
            ),
            window(actions::MINIMIZE_WINDOW, keys::DOWN, EditorWindow::minimize),
            window(actions::MAXIMIZE_WINDOW, keys::UP, |window| {
                window.toggle_maximized();
                true
            }),
        ]);
    }

    /// `onValidateCommand` — whether it would run a command.
    fn can_run(&self, command: &str) -> bool {
        let history = self.history_view();
        match command {
            "save" => self.project.borrow().is_some(),
            "undo" => history.is_some_and(HistoryView::can_undo),
            "redo" => history.is_some_and(HistoryView::can_redo),
            _ => false,
        }
    }

    /// `onExecuteCommand`.
    fn on_command(&self, event: &mut UIEvent) {
        let command = event.command.clone().unwrap_or_default();
        if !self.can_run(&command) {
            return;
        }
        event.stop_propagation();
        match command.as_str() {
            "undo" => {
                self.history_view().map(HistoryView::undo);
            }
            "redo" => {
                self.history_view().map(HistoryView::redo);
            }
            _ => self.save_project(None, true),
        }
    }

    // ---- settings ----

    fn add_settings(&self, own: &UIElement) {
        let shown = Shown {
            host: Rc::clone(&self.host),
            editor: own.downgrade(),
        };
        let appearance = AppearanceSettings::new(own, shown);
        let keymap = KeymapSettings::new(&self.keymap);
        self.settings.register(Rc::clone(&appearance) as _);
        self.settings.register(Rc::clone(&self.behavior) as _);
        self.settings.register(Rc::new(keymap.clone()));
        let _ = self.appearance.set(appearance);
        // A file that cannot be read is no reason not to open. It is put aside when it is written again.
        let _ = self.settings.load_from_file();
        // `migrateLegacySettings`.
        if self.behavior.get().should_close_on_esc {
            keymap.bind_if_unset(actions::CLOSE_EDITOR, KeyChord::key(keys::ESCAPE));
        }
        self.settings.apply();
    }

    /// `applyCurrentSettings` and `saveAllSettingsToFile`, if anything was changed.
    pub fn save_settings(&self) {
        if self.settings.is_dirty() {
            self.settings.apply();
            self.complain(self.settings.save_to_file());
        }
    }

    /// `saveAllSettingsToFile` alone, for what the editor is not to go by now.
    pub(super) fn write_settings(&self) {
        self.complain(self.settings.save_to_file());
    }

    /// `openSettingsPanel`. `None` outside of a UI.
    pub fn open_settings(&self) -> Option<UIElement> {
        let own = self.own.get()?;
        let element = self.kit.element(Dialog::new(&self.kit));
        let dialog = element.widget::<Dialog>()?;
        dialog.set_auto_close(false).set_title("editor.settings");
        dialog.content.add_child(&self.settings.panel(&self.kit));
        dialog.set_window(
            own.position() + (own.size() - SETTINGS_SIZE) / 2.0,
            SETTINGS_SIZE,
        );
        dialog.add_confirm(with_editor(&own, Self::save_settings));
        let (cancelled, restore) = (
            element.downgrade(),
            with_editor(&own, |editor| {
                editor.settings.restore();
                editor.settings.apply();
            }),
        );
        dialog.add_button("ldlib.gui.tips.cancel", "__cancel-button__", move || {
            restore();
            let dialog = cancelled.upgrade();
            if let Some(dialog) = dialog.as_ref().and_then(UIElement::widget::<Dialog>) {
                dialog.close();
            }
        });
        let save = with_editor(&own, Self::save_settings);
        let apply = dialog.add_button("ldlib.gui.tips.apply", "__apply-button__", save);
        apply.set_active(false);
        element.on(
            EventKind::Tick,
            method(&own, move |editor: &Self, _| {
                let is_dirty = editor.settings.is_dirty();
                if apply.is_active() != is_dirty {
                    apply.set_active(is_dirty);
                }
            }),
        );
        self.show(&element).then_some(element)
    }

    // ---- projects ----

    /// `getCurrentProject`.
    pub fn project(&self) -> Option<OpenProject> {
        self.project.borrow().clone()
    }

    /// Hears of projects that are opened and closed.
    pub fn on_project(&self, listener: impl Fn(&Self, &OpenProject, ProjectEvent) + 'static) {
        self.on_project.borrow_mut().push(Rc::new(listener));
    }

    fn tell(&self, open: &OpenProject, event: ProjectEvent) {
        let listeners = self.on_project.borrow().clone();
        for listener in listeners {
            listener(self, open, event);
        }
    }

    /// `getTitle` — what is open, and where it is.
    pub fn title(&self) -> Text {
        let Some(open) = self.project() else {
            return "editor.empty_editor".into();
        };
        let lang = self.kit.game.localization();
        let name = lang.format(open.kind.name(), &[]);
        let mut title = lang.format("editor.open_project", &[&name]);
        if let Some(file) = open.file {
            title += &format!(" - {}", file.display());
        }
        Text::literal(title)
    }

    /// `FileMenu.getProjectType` — which of its types can open a file.
    pub fn project_type_of(&self, file: &Path) -> Option<Rc<dyn ProjectType>> {
        let name = file.file_name()?.to_string_lossy();
        let mut kinds = self.options.project_types.iter();
        // By its name first, for this is asked for every file of a folder.
        let kind = kinds.find(|kind| name.ends_with(kind.suffix()))?;
        let found = self.options.store.files().locate(file)?;
        found.is_file().then(|| Rc::clone(kind))
    }

    /// `FileMenu.openProject` — reads a project and opens it, or says that it could not. False when the file
    /// is none of its types.
    pub fn open_project(&self, file: &Path) -> bool {
        let Some(kind) = self.project_type_of(file) else {
            return false;
        };
        match kind.load(file, self.options.store.files()) {
            Ok(project) => self.load_project(&kind, project, Some(file.to_owned())),
            Err(_) => {
                let notice = Dialog::notice(&self.kit, "editor.error", "editor.loading_failed");
                self.show(&notice);
            }
        }
        true
    }

    /// `FileMenu.onOpenProject` — asks for one. False outside of a UI.
    pub fn ask_for_project(&self) -> bool {
        let Some(own) = self.own.get().map(|own| own.downgrade()) else {
            return false;
        };
        let suffixes = self.options.project_types.iter().map(|kind| kind.suffix());
        let suffixes: Vec<_> = suffixes.collect();
        let request = FileRequest {
            filter: Some(suffix_filter(&suffixes)),
            ..FileRequest::new(self.options.store.projects_folder(), true)
        };
        let title = "ldlib.gui.editor.tips.load_project";
        let result = move |file: &Path| {
            let own = own.upgrade();
            if let Some(editor) = own.as_ref().and_then(UIElement::widget::<Self>) {
                editor.open_project(file);
            }
        };
        let dialog = file_dialog(
            &self.kit,
            self.options.store.files(),
            title,
            request,
            result,
        );
        dialog.is_some_and(|dialog| self.show(&dialog))
    }

    /// `loadProject` — opens a project. With one open already it asks whether to do so in another editor of
    /// the window, and without a window it closes that first, which may be asked about too.
    pub fn load_project(
        &self,
        kind: &Rc<dyn ProjectType>,
        project: Box<dyn Project>,
        file: Option<PathBuf>,
    ) {
        let open = OpenProject {
            kind: Rc::clone(kind),
            project: Rc::new(RefCell::new(project)),
            file,
        };
        if self.project.borrow().is_none() {
            self.load_new(open);
            return;
        }
        let instead = open.clone();
        let replace: Then = Rc::new(move |editor| editor.load_new(instead.clone()));
        let (Some(own), Some(window)) = (self.own.get(), self.window()) else {
            self.close_project(Some(replace));
            return;
        };
        let (own, window) = (own.downgrade(), window.downgrade());
        let result = move |is_another| {
            let (own, window) = (own.upgrade(), window.upgrade());
            let window = window.as_ref().and_then(UIElement::widget::<EditorWindow>);
            if is_another {
                let other = window.and_then(EditorWindow::create_editor);
                if let Some(editor) = other.as_ref().and_then(UIElement::widget::<Self>) {
                    editor.load_new(open.clone());
                }
            } else if let Some(editor) = own.as_ref().and_then(UIElement::widget::<Self>) {
                editor.close_project(Some(Rc::clone(&replace)));
            }
        };
        let info = "editor.loadProject.info";
        self.show(&Dialog::check(&self.kit, "Dialog.info", info, result));
    }

    /// `loadNewProject`.
    fn load_new(&self, open: OpenProject) {
        self.project.replace(Some(open.clone()));
        self.saved.take();
        let state = RecordAction::with(
            &open.project,
            |project| Value::Object(project.save()),
            |project, saved| {
                project.load(saved.as_object().unwrap_or(&CompoundTag::new()));
                saved.is_object()
            },
        );
        if let Some(history) = self.history_view() {
            history.push("editor.open", EditAction::Record(state), None, false);
        }
        open.project.borrow_mut().on_open(&self.keymap);
        self.tell(&open, ProjectEvent::Opened);

        let (store, behavior) = (&self.options.store, self.behavior.get());
        if behavior.restore_layout_on_project_open
            // One that is broken is as good as none, and the next one takes its place.
            && let Ok(saved) = store.layout(open.kind.name())
        {
            if let Some(layout) = &saved.layout {
                self.apply_layout(layout);
            }
            // Before the windows, which know better where they are.
            self.placements.borrow_mut().extend(saved.placements);
            self.restore_floating(&saved.floating);
        }
        let Some(file) = &open.file else {
            return;
        };
        self.record_recent(&open.kind, file);
        let folder = store.browser_folder(file).ok().flatten();
        let folder = folder.filter(|_| behavior.restore_asset_browser_path);
        if let (Some(folder), Some(view)) = (folder, self.resources.widget::<ResourceView>()) {
            view.browser().open_folder(&folder);
        }
    }

    /// `recordRecentProject` — whenever it has a file, for one that is new has none until it is saved.
    fn record_recent(&self, kind: &Rc<dyn ProjectType>, file: &Path) {
        let limit = usize::try_from(self.behavior.get().recent_project_count).unwrap_or(0);
        // Nothing is lost that the user made.
        let _ = self
            .options
            .store
            .add_recent_project(file, kind.name(), limit);
    }

    /// `closeCurrentProject` — asks whether to save it, closes it, and goes on. Without one it goes on at
    /// once.
    pub fn close_project(&self, then: Option<Then>) {
        self.ask_to_save(Rc::new(move |editor| {
            editor.end_project();
            if let Some(then) = &then {
                then(editor);
            }
        }));
    }

    fn end_project(&self) {
        let view = self.resources.widget::<ResourceView>();
        if let Some(open) = self.project() {
            let folder = view.and_then(|view| view.browser().folder());
            if let Some((file, folder)) = open.file.as_ref().zip(folder) {
                let _ = self.options.store.set_browser_folder(file, &folder);
            }
            let saved = SavedLayout {
                floating: self.capture_floating(),
                layout: Some(self.layout()),
                placements: self.placements.borrow().clone(),
            };
            // `saveLayoutAndCloseFloating`. As in Java: it is only where things were.
            let _ = self.options.store.save_layout(open.kind.name(), &saved);
            self.close_all_floating();
            open.project.borrow_mut().on_close();
            self.tell(&open, ProjectEvent::Closed);
            self.project.take();
        }
        self.saved.take();
        if let Some(inspector) = self.inspector.widget::<Inspector>() {
            inspector.clear();
        }
        if let Some(view) = view {
            view.clear();
        }
        if let Some(history) = self.history_view() {
            history.clear();
        }
    }

    /// `isCurrentProjectDirty` — whether closing it would lose something. One that was never saved is, and
    /// one whose file cannot be read.
    pub fn is_project_dirty(&self) -> bool {
        self.project().is_some_and(|open| {
            let files = self.options.store.files();
            let project = open.project.borrow();
            let is_dirty = open
                .file
                .map(|file| open.kind.is_dirty(&**project, &file, files));
            is_dirty.is_none_or(|is_dirty| is_dirty.unwrap_or(true))
        })
    }

    /// `askToSaveProject` — goes on once the project is saved, or the user does not want it to be, or it
    /// does not have to. Cancelling, and a save that fails, ends it there.
    pub fn ask_to_save(&self, then: Then) {
        if !self.is_project_dirty() {
            then(self);
            return;
        }
        let Some(own) = self.own.get().map(|own| own.downgrade()) else {
            return;
        };
        let result = move |is_saved| {
            let own = own.upgrade();
            let Some(editor) = own.as_ref().and_then(UIElement::widget::<Self>) else {
                return;
            };
            if is_saved {
                editor.save_project(Some(Rc::clone(&then)), true);
            } else {
                then(editor);
            }
        };
        let title = "ldlib.gui.editor.tips.save_project";
        let info = "ldlib.gui.editor.tips.ask_to_save";
        let element = Dialog::check(&self.kit, title, info, result);
        let Some(dialog) = element.widget::<Dialog>() else {
            return;
        };
        dialog.add_cancel();
        let label = self.kit.element(TextElement::label(&self.kit));
        label.layout().flex(Some(1.0));
        let style = label.style();
        style.set(P::VERTICAL_ALIGN, Vertical::Center);
        style.set(P::HORIZONTAL_ALIGN, Horizontal::Center);
        style.set(P::TEXT_WRAP, TextWrap::HoverRoll);
        style.set_overflow_visible(false);
        if let Some(label) = label.widget::<TextElement>() {
            label.set_text(self.title());
        }
        dialog.title_bar.add_child(&label);
        let first = dialog.buttons.children().into_iter().next();
        if let Some(button) = first.as_ref().and_then(UIElement::widget::<Button>) {
            button.set_text("ldlib.gui.editor.menu.save");
        }
        self.show(&element);
    }

    /// `saveProject` — to its file, or asks for one. `then` is for when it is saved, after it was said, with
    /// `is_told`.
    pub fn save_project(&self, then: Option<Then>, is_told: bool) {
        let Some(open) = self.project() else {
            return;
        };
        let Some(file) = &open.file else {
            self.save_project_as(then);
            return;
        };
        if !self.write_project(&open, file) {
            return;
        }
        self.record_recent(&open.kind, file);
        let saved = "ldlib.gui.editor.menu.save_success";
        match (then, self.own.get()) {
            (Some(then), Some(own)) if is_told => {
                let notice = Dialog::notice(&self.kit, "ldlib.gui.editor.menu.save", saved);
                if let Some(dialog) = notice.widget::<Dialog>() {
                    dialog.on_close(with_editor(&own, move |editor| then(editor)));
                }
                self.show(&notice);
            }
            (Some(then), _) => then(self),
            (None, _) if is_told => {
                self.show(&Dialog::passing_notice(&self.kit, saved, NOTICE));
            }
            (None, _) => {}
        }
    }

    /// `saveAsProject` — asks where to.
    pub fn save_project_as(&self, then: Option<Then>) {
        let (Some(open), Some(own)) = (self.project(), self.own.get()) else {
            return;
        };
        let store = &self.options.store;
        let (projects, kind) = (store.projects_folder(), &open.kind);
        let (folder, initial) = {
            let project = open.project.borrow();
            let new = || kind.default_save_file(&**project, &projects, store.files());
            let initial = open.file.clone().unwrap_or_else(new);
            (kind.save_folder(&**project, &projects), initial)
        };
        let request = FileRequest {
            initial: Some(initial),
            filter: Some(suffix_filter(&[kind.suffix()])),
            ..FileRequest::new(folder, false)
        };
        let own = own.downgrade();
        let result = move |file: &Path| {
            let own = own.upgrade();
            if let Some(editor) = own.as_ref().and_then(UIElement::widget::<Self>) {
                editor.save_to(file, then.clone());
            }
        };
        let title = "ldlib.gui.editor.tips.save_as";
        let dialog = file_dialog(&self.kit, store.files(), title, request, result);
        if let Some(dialog) = dialog {
            self.show(&dialog);
        }
    }

    /// Saves the project to another file, which is its own from then on. A name without the suffix gets it.
    fn save_to(&self, file: &Path, then: Option<Then>) {
        let Some(open) = self.project().filter(|_| !file.is_dir()) else {
            return;
        };
        let mut name = file.file_name().unwrap_or_default().to_owned();
        if !name.to_string_lossy().ends_with(open.kind.suffix()) {
            name.push(open.kind.suffix());
        }
        let file = file.with_file_name(name);
        if !self.write_project(&open, &file) {
            return;
        }
        self.record_recent(&open.kind, &file);
        self.project.replace(Some(OpenProject {
            file: Some(file),
            ..open
        }));
        if let Some(then) = then {
            then(self);
        }
    }

    /// `writeProject`. A failure is shown, and never taken for a save.
    fn write_project(&self, open: &OpenProject, file: &Path) -> bool {
        if self.options.store.files().is_packed(file) {
            let info = "editor.assets.read_only_save";
            self.show(&Dialog::notice(&self.kit, SAVE_FAILED, info));
            return false;
        }
        let project = open.project.borrow();
        self.complain(open.kind.save(&**project, file))
    }

    // ---- closing ----

    /// `close` — the whole window it is in, with the other editors.
    pub fn close(&self) {
        let window = self.window();
        match window.as_ref().and_then(UIElement::widget::<EditorWindow>) {
            Some(window) => window.close_window(),
            None => self.exit(None),
        }
    }

    /// `exit` — closes this editor, with its project, and goes on. The window stays while there are others.
    pub fn exit(&self, then: Option<Then>) {
        self.close_project(Some(Rc::new(move |editor| {
            editor.close_all_floating();
            let (own, window) = (editor.own.get(), editor.window());
            let window = window.as_ref().and_then(UIElement::widget::<EditorWindow>);
            match (window, own) {
                (Some(window), Some(own)) => {
                    window.remove_editor(&own);
                }
                _ => editor.host.close_screen(),
            }
            if let Some(then) = &then {
                then(editor);
            }
        })));
    }

    /// `focusIfNothingElseIs` — shortcuts go by the focus, and there should be some before the first click.
    fn focus_first(&self) {
        if let Some(own) = self.own.get()
            && let Some(ui) = own.ui().filter(|ui| ui.focused().is_none())
        {
            ui.request_focus(Some(&own));
        }
    }
}

impl Widget for Editor {
    fn element_name(&self) -> &str {
        "editor"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.add_class("__editor__");
        element.layout().width(FULL).height(FULL);
        // So that a click anywhere in it leaves the focus in here.
        element.set_focusable(true);
        element.add_child(&self.top);
        self.area.add_class("__editor_main__");
        self.area.layout().height(Length::Auto).flex(Some(1.0));
        element.add_child(&self.area);
        if let Some(button) = self.close_button.widget::<Button>() {
            button.on_click(method(element, |own: &Self, _| own.close()));
        }

        // Before the settings are read, which only say what is different about these.
        self.add_actions(element);
        let has_project = {
            let own = element.downgrade();
            move || {
                let own = own.upgrade();
                let editor = own.as_ref().and_then(UIElement::widget::<Self>);
                editor.is_some_and(|editor| editor.project.borrow().is_some())
            }
        };
        self.keymap.install(element, has_project);
        self.add_settings(element);
        for menu in [&self.file_menu, &self.view_menu] {
            self.add_menu(menu);
        }
        if let Some(area) = self.dock_area() {
            self.add_to_tab_menu(element, area);
        }
        let right = Place::new(RIGHT);
        let bottom = Place {
            is_bottom: true,
            ..Place::new(BOTTOM)
        };
        let view = |name, picture: &str, element| {
            let picture = if picture.is_empty() {
                Texture::default()
            } else {
                icon(picture)
            };
            View::new(name, picture, element)
        };
        let inspector = view("editor.view.inspector", "settings", &self.inspector);
        self.add_view(inspector, right.clone());
        self.add_view(view("editor.view.history", "history", &self.history), right);
        self.add_view(view("editor.view.resources", "", &self.resources), bottom);

        element.on(
            EventKind::ValidateCommand,
            method(element, |own: &Self, event| {
                if own.can_run(event.command.as_deref().unwrap_or_default()) {
                    event.stop_propagation();
                }
            }),
        );
        element.on(EventKind::ExecuteCommand, method(element, Self::on_command));
        for kind in [EventKind::Added, EventKind::UiChanged] {
            element.on(kind, method(element, |own: &Self, _| own.focus_first()));
        }
        element.on_capture(
            EventKind::Focus,
            method(element, |own: &Self, event| {
                let area = own.dock_area();
                let pane = area.and_then(|area| area.pane_around(&event.target));
                if pane.is_some() {
                    own.active.set(pane);
                }
            }),
        );
        let history = self.history.downgrade();
        element.on_capture(EventKind::MouseDown, move |_| end_gesture(&history));
        element.on(
            EventKind::Removed,
            method(element, |own: &Self, _| {
                // Their windows are not in the UI it leaves, and would stay behind.
                let window = own.window();
                let window = window.as_ref().and_then(UIElement::widget::<EditorWindow>);
                if !window.is_some_and(EditorWindow::is_kept) {
                    own.close_all_floating();
                }
            }),
        );
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::fs;

    use serde_json::json;

    use super::super::area::tests::press;
    use super::super::dock::{Edge, LEFT};
    use super::super::history_view::set_to;
    use super::super::store::tests::scratch;
    use super::super::window::tests::{Desktop, TestHost};
    use super::*;
    use crate::configurator::core::{ConfigurableHistory, ConfiguratorGroup, IConfigurable};
    use crate::gui::ui::elements::Bindable;
    use crate::gui::ui::elements::fixture::{Bench, CTRL, NONE, drag, of};
    use crate::gui::ui::elements::text_field::TextField;
    use crate::syncdata::Subscription;
    use crate::utils::scope::Scope;

    /// A project of one number, that brings an action.
    pub struct Counter {
        number: Rc<Cell<i32>>,
        action: Option<Subscription>,
    }

    impl Project for Counter {
        fn save(&self) -> CompoundTag {
            [("number".to_owned(), json!(self.number.get()))]
                .into_iter()
                .collect()
        }

        fn load(&mut self, saved: &CompoundTag) {
            let number = saved.get("number").and_then(Value::as_i64);
            self.number.set(number.unwrap_or(0) as i32);
        }

        fn on_open(&mut self, keymap: &Keymap) {
            self.action = Some(keymap.register(EditorAction::new("counter:add", |_| true)));
        }

        fn on_close(&mut self) {
            if let Some(mut action) = self.action.take() {
                action.unsubscribe();
            }
        }
    }

    /// The type, and the number of the project it made last.
    pub struct CounterType(pub &'static str, Rc<RefCell<Rc<Cell<i32>>>>);

    impl ProjectType for CounterType {
        fn name(&self) -> &str {
            self.0
        }

        fn suffix(&self) -> &str {
            if self.0 == "ui" { ".ui" } else { ".graph" }
        }

        fn create(&self) -> Box<dyn Project> {
            let number = Rc::new(Cell::new(0));
            self.1.replace(Rc::clone(&number));
            Box::new(Counter {
                number,
                action: None,
            })
        }
    }

    /// An editor in a UI of 400 by 300.
    pub struct Fixture {
        pub bench: Bench,
        pub desktop: Rc<Desktop>,
        pub element: UIElement,
        pub ui: ModularUI,
        number: Rc<RefCell<Rc<Cell<i32>>>>,
        _scope: Scope<'static>,
    }

    impl Fixture {
        pub fn new() -> Self {
            let test = Self::with_windows();
            test.desktop.is_full.set(true);
            test
        }

        /// One whose views float in windows of the system.
        pub fn with_windows() -> Self {
            let (store, _, scope) = scratch();
            Self::in_folder(store, scope)
        }

        fn in_folder(store: EditorStore, scope: Scope<'static>) -> Self {
            let bench = Bench::new();
            let host = TestHost::default();
            let desktop = Rc::clone(&host.0);
            let number = Rc::new(RefCell::default());
            let kind = |name| Rc::new(CounterType(name, Rc::clone(&number))) as Rc<dyn ProjectType>;
            let options = EditorOptions {
                host: Rc::new(host),
                project_types: vec![kind("ui"), kind("graph")],
                ..EditorOptions::new("test", store)
            };
            let element = bench.tools.element(Editor::new(&bench.tools, options));
            let root = bench.kit.element("root", "width: 100%; height: 100%");
            root.add_child(&element);
            let ui = bench.kit.run(&root, 400, 300, "");
            Self {
                bench,
                desktop,
                element,
                ui,
                number,
                _scope: scope,
            }
        }

        pub fn editor(&self) -> &Editor {
            of(&self.element)
        }

        /// A view that can be closed, at an anchor.
        pub fn add(&self, name: &str, anchor: &str) -> ViewId {
            let element = self.bench.kit.element(name, "");
            let view = View {
                can_close: true,
                ..View::new(name, Texture::default(), &element)
            };
            self.editor().add_view(view, Place::new(anchor))
        }

        pub fn element(&self, view: ViewId) -> UIElement {
            self.editor().view(view).unwrap().element
        }

        fn number(&self) -> Rc<Cell<i32>> {
            Rc::clone(&self.number.borrow())
        }

        fn new_project(&self) {
            let kind = Rc::clone(&self.editor().options.project_types[0]);
            self.editor().load_project(&kind, kind.new_project(), None);
        }

        fn dialogs(&self) -> usize {
            self.ui.select("dialog").len()
        }

        fn history(&self) -> &HistoryView {
            of(&self.editor().history)
        }

        fn names_in(&self, anchor: &str) -> Vec<String> {
            let dock = self.editor().dock();
            let pane = dock.pane(dock.at(&Place::new(anchor))).unwrap();
            let names = pane
                .views()
                .iter()
                .map(|view| self.editor().views.name(*view).unwrap());
            names.collect()
        }
    }

    #[test]
    fn an_editor_opens_with_its_own_views() {
        let test = Fixture::new();
        let editor = test.editor();
        assert!(test.ui.settle());
        let right = ["editor.view.inspector", "editor.view.history"];
        assert_eq!(test.names_in(RIGHT), right);
        assert_eq!(test.names_in(BOTTOM), ["editor.view.resources"]);
        assert!(test.names_in(CENTER).is_empty() && test.names_in(LEFT).is_empty());
        assert_eq!(editor.top.size(), Vec2::new(400.0, 15.0));
        assert_eq!(editor.area.size(), Vec2::new(400.0, 285.0));
        assert!(
            test.element.is_focused(),
            "a shortcut works before the first click"
        );
        assert_eq!(editor.title(), "editor.empty_editor".into());

        // With no views at all it is an editor all the same.
        for view in editor.all_views() {
            assert!(editor.remove_view(view) && !editor.remove_view(view));
        }
        assert!(editor.dock().is_empty() && editor.dock().panes().len() == 4);
        assert!(test.ui.settle());
        test.ui.tick();
        assert_eq!(editor.active_pane(), None);
        assert!(!editor.cycle_view(1) && !editor.toggle_pane_maximized());
        assert!(!editor.command("undo") && !editor.command("save"));

        let weak = test.element.downgrade();
        test.element.remove_self();
        drop(test);
        assert!(weak.upgrade().is_none(), "it does not hold itself");
    }

    #[test]
    fn a_layout_comes_back_with_the_project() {
        let test = Fixture::new();
        let editor = test.editor();
        let views = |editor: &Editor| {
            let kit = editor.kit.clone();
            editor.on_project(move |editor, _, event| {
                for name in ["one", "two", "three"] {
                    if event == ProjectEvent::Opened {
                        let element = kit.part("");
                        let view = View::new(name, Texture::default(), &element);
                        editor.add_view(view, Place::new(CENTER));
                    } else {
                        let is_it =
                            |view: &ViewId| editor.views.name(*view).as_deref() == Some(name);
                        let view = editor.all_views().into_iter().find(is_it).unwrap();
                        assert!(editor.remove_view(view));
                    }
                }
            });
        };
        views(editor);
        test.new_project();
        let before = editor.layout();
        let named = |name: &str| {
            let views = editor.all_views().into_iter();
            views
                .rev()
                .find(|view| editor.views.name(*view).as_deref() == Some(name))
                .unwrap()
        };
        test.ui.settle();
        let center = editor.dock().pane_of(named("one")).unwrap().id();
        editor.edit_dock(|dock| dock.split(named("two"), center, Edge::Bottom));
        editor.edit_dock(|dock| {
            dock.insert(
                named("editor.view.history"),
                dock.at(&Place::new(LEFT)),
                None,
            )
        });
        test.ui.settle();
        // The edge of the pane to the right.
        let edge = editor.area.size().x * 0.8;
        drag(&test.ui, (edge - 1.0, 200.0), (200.0, 200.0));
        assert!(editor.float(named("three")));
        let changed = editor.layout();
        assert!(changed != before && changed.percentage == 50.0);

        let done = Rc::new(Cell::new(false));
        let is_done = Rc::clone(&done);
        editor.close_project(Some(Rc::new(move |_| is_done.set(true))));
        assert!(!done.get(), "it was never saved, and that is asked about");
        press(&test.ui, ".__reject-button__");
        assert!(done.get() && editor.project().is_none());
        assert!(editor.floating_windows().is_empty() && editor.all_views().len() == 3);

        // In another editor of the same game.
        let store = editor.options.store.clone();
        let again = Fixture::in_folder(store, Scope::new(|| {}));
        again.desktop.is_full.set(true);
        views(again.editor());
        again.new_project();
        assert_eq!(again.editor().layout(), changed);
        assert_eq!(again.editor().floating_windows().len(), 1);
        // One that comes later goes where one of its name was.
        again.editor().edit_dock(|dock| {
            let view = dock.views().into_iter().next().unwrap();
            dock.remove(view);
        });
        let late = again.add("two", RIGHT);
        let pane = again.editor().dock().pane_of(late).unwrap().id();
        assert_ne!(pane, again.editor().dock().at(&Place::new(RIGHT)));
        // Unless the user wants none of it.
        let behavior = crate::editor::settings::pages::Behavior {
            restore_layout_on_project_open: false,
            ..again.editor().behavior.get()
        };
        again.editor().behavior.set(behavior);
        again.editor().close_project(None);
        press(&again.ui, ".__reject-button__");
    }

    #[test]
    fn a_project_is_saved_and_asked_about() {
        let test = Fixture::new();
        let editor = test.editor();
        assert!(!editor.is_project_dirty());
        test.new_project();
        assert!(editor.is_project_dirty() && editor.keymap.action("counter:add").is_some());
        let file = editor.options.store.projects_folder().join("mine");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        editor.save_to(&file, None);
        let file = file.with_file_name("mine.ui");
        assert!(file.is_file() && !editor.is_project_dirty());
        assert_eq!(editor.project().unwrap().file.as_ref(), Some(&file));
        let title = editor.title().0[0].content.clone();
        assert!(title.ends_with("mine.ui"), "{title}");
        let kinds = &editor.options.project_types;
        assert_eq!(
            editor.options.store.recent_projects(kinds).unwrap(),
            std::slice::from_ref(&file)
        );

        // By its key, with something to say about it.
        test.number().set(5);
        assert!(editor.is_project_dirty());
        test.ui.key_pressed('S' as i32, 0, CTRL);
        assert!(!editor.is_project_dirty() && test.dialogs() == 1);
        for _ in 0..60 {
            test.ui.tick();
        }
        assert_eq!(test.dialogs(), 0);

        // Closing it: cancelled, and then with a save.
        test.number().set(6);
        editor.close();
        press(&test.ui, ".__cancel-button__");
        assert!(editor.project().is_some() && test.desktop.closed_screens.get() == 0);
        editor.close();
        press(&test.ui, ".__confirm-button__");
        assert!(
            editor.project().is_some(),
            "it says that it was saved first"
        );
        press(&test.ui, ".__confirm-button__");
        assert!(editor.project().is_none() && test.desktop.closed_screens.get() == 1);
        assert!(editor.keymap.action("counter:add").is_none());

        assert!(editor.open_project(&file));
        assert_eq!(test.number().get(), 6);
        // Another one, instead of it. Nothing was changed, so nothing is asked.
        test.new_project();
        assert_eq!((test.number().get(), test.dialogs()), (0, 0));
        assert!(!editor.open_project(&file.with_extension("txt")));
        assert!(!editor.open_project(&file.with_file_name("gone.ui")));
    }

    #[test]
    fn a_save_that_fails_loses_nothing() {
        let test = Fixture::new();
        let editor = test.editor();
        test.new_project();
        let folder = editor.options.store.projects_folder();
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("file"), "").unwrap();
        editor.save_to(&folder.join("file").join("a.ui"), None);
        assert!(editor.project().unwrap().file.is_none() && test.dialogs() == 1);
        press(&test.ui, ".__confirm-button__");

        let file = folder.join("b.ui");
        editor.save_to(&file, None);
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        let gone = Rc::new(Cell::new(false));
        let is_gone = Rc::clone(&gone);
        editor.close_project(Some(Rc::new(move |_| is_gone.set(true))));
        press(&test.ui, ".__confirm-button__");
        assert!(!gone.get() && editor.project().is_some());
        press(&test.ui, ".__confirm-button__");
        assert_eq!(test.dialogs(), 0);

        // One that is broken is not opened, and what is open stays.
        let broken = folder.join("c.ui");
        fs::write(&broken, "{").unwrap();
        assert!(editor.open_project(&broken));
        assert_eq!(
            (test.dialogs(), editor.project().unwrap().file),
            (1, Some(file))
        );
    }

    #[test]
    fn a_store_that_is_broken_does_not_keep_an_editor_from_opening() {
        let (store, game, scope) = scratch();
        let layouts = game.join("ldlib2").join("editor_layouts");
        fs::create_dir_all(&layouts).unwrap();
        fs::create_dir_all(store.settings_file().parent().unwrap()).unwrap();
        for file in ["projects.json", "resource_views.json", "layout.ui.json"] {
            fs::write(layouts.join(file), "nothing").unwrap();
        }
        fs::write(store.settings_file(), "[").unwrap();
        let test = Fixture::in_folder(store, scope);
        test.desktop.is_full.set(true);
        let editor = test.editor();
        let kinds = &editor.options.project_types;
        assert!(editor.options.store.recent_projects(kinds).is_err());
        editor.file_menu.build(editor);
        let before = editor.layout();
        test.new_project();
        assert_eq!(editor.layout(), before);
        fs::create_dir_all(editor.options.store.projects_folder()).unwrap();
        let file = editor.options.store.projects_folder().join("a.ui");
        editor.save_to(&file, None);
        assert_eq!(editor.options.store.recent_projects(kinds).unwrap(), [file]);
        assert_eq!(
            fs::read(layouts.join("projects.json.broken")).unwrap(),
            b"nothing"
        );
        editor.close_project(None);
        assert_eq!(
            editor.options.store.layout("ui").unwrap().layout,
            Some(before)
        );
    }

    /// Something to inspect that is one number.
    struct Object(Rc<RefCell<i32>>);

    impl IConfigurable for Object {
        fn build_configurator(&self, father: &mut ConfiguratorGroup) {
            use crate::configurator::accessors::{IConfiguratorAccessor, ValueAccessor};
            use crate::configurator::core::{
                Binding, Configurable, Editor as Kind, NumberEditor, NumberType,
            };
            let (read, write) = (Rc::clone(&self.0), Rc::clone(&self.0));
            let binding = Binding::new(
                move || json!(*read.borrow()),
                move |value| *write.borrow_mut() = value.as_i64().unwrap_or(0) as i32,
            );
            let number = Kind::Number(NumberEditor::new(NumberType::Integer, None));
            let row = ValueAccessor::widget(json!(0), number);
            father.add(row.create("size", binding, &Configurable::default()));
        }

        fn create_history_recorder(&self) -> Option<ConfigurableHistory> {
            let object = Rc::clone(&self.0);
            Some(Rc::new(move || RecordAction::of(&object)))
        }
    }

    #[test]
    fn what_is_done_can_be_undone_by_its_keys() {
        let test = Fixture::new();
        let editor = test.editor();
        test.new_project();
        let history = test.history();
        assert_eq!(history.names(), ["editor.open"]);
        // There is nothing before that.
        test.ui.key_pressed('Z' as i32, 0, CTRL);
        assert_eq!(history.current(), Some(0));
        let number = test.number();
        for value in [1, 2] {
            history.push("count", set_to(&number, value), None, true);
        }
        test.ui.key_pressed('Z' as i32, 0, CTRL);
        assert_eq!((number.get(), history.current()), (1, Some(1)));
        test.ui.key_pressed('Z' as i32, 0, CTRL);
        test.ui.key_pressed('Z' as i32, 0, CTRL);
        assert_eq!((number.get(), history.current()), (0, Some(0)));
        test.ui.key_pressed('Y' as i32, 0, CTRL);
        assert_eq!(number.get(), 1);

        // What is edited in the inspector is in there, too.
        let object = Rc::new(RefCell::new(3));
        let inspector: &Inspector = of(&editor.inspector);
        inspector.inspect(Rc::new(Object(Rc::clone(&object))));
        test.ui.settle();
        let is_field = |element: &UIElement| element.widget::<TextField>().is_some();
        let field = editor
            .inspector
            .flatten()
            .into_iter()
            .find(is_field)
            .unwrap();
        for text in ["4", "45"] {
            of::<TextField>(&field).set_value(text.to_owned(), true);
        }
        assert_eq!(*object.borrow(), 45);
        let names = history.names();
        assert_eq!(
            names[names.len() - 2..],
            ["editor.inspector.history", "size"]
        );
        test.element.focus();
        test.ui.key_pressed('Z' as i32, 0, CTRL);
        assert_eq!(*object.borrow(), 3, "it was typed in one go");
        // A press begins another edit.
        test.ui.key_pressed('Y' as i32, 0, CTRL);
        test.ui.mouse_pressed(Vec2::new(150.0, 100.0), 0);
        *object.borrow_mut() = 7;
        let count = history.names().len();
        history.push(
            "size",
            EditAction::Record(RecordAction::of(&object)),
            Some("inspector"),
            false,
        );
        assert_eq!(history.names().len(), count + 1);
        editor.close_project(None);
        press(&test.ui, ".__reject-button__");
        assert!(history.names().is_empty() && inspector.inspected().is_none());
    }

    #[test]
    fn shortcuts_are_about_the_pane_the_user_is_in() {
        let test = Fixture::new();
        let editor = test.editor();
        let [a, b, c] = ["a", "b", "c"].map(|name| test.add(name, CENTER));
        test.ui.settle();
        let front = || {
            let dock = editor.dock();
            dock.pane_of(a).unwrap().selected().unwrap()
        };
        // Nothing was clicked yet, and the middle is where the work is.
        test.ui.key_pressed(keys::PAGE_DOWN, 0, CTRL);
        assert_eq!(front(), b);
        for (key, expected) in [(keys::TAB, c), (keys::PAGE_DOWN, a), (keys::PAGE_UP, c)] {
            test.ui.key_pressed(key, 0, CTRL);
            assert_eq!(front(), expected);
        }
        editor.inspector.set_focusable(true);
        editor.inspector.focus();
        let right = editor.dock().at(&Place::new(RIGHT));
        assert_eq!(editor.active_pane(), Some(right));
        // It is remembered while a menu has the focus.
        test.ui.request_focus(None);
        assert_eq!(editor.active_pane(), Some(right));
        test.element.focus();
        test.ui.key_pressed('M' as i32, 0, CTRL);
        assert_eq!(editor.dock().maximized(), Some(right));
        test.ui.key_pressed('M' as i32, 0, CTRL);
        assert_eq!(editor.dock().maximized(), None);
        // Neither of these has a window to do it to.
        test.ui.key_pressed(
            keys::DOWN,
            0,
            crate::gui::ui::widget::Modifiers { alt: true, ..CTRL },
        );
        test.ui.key_pressed(keys::ESCAPE, 0, NONE);
        assert_eq!(test.desktop.closed_screens.get(), 0);
    }

    #[test]
    fn settings_are_kept_once_they_are_applied() {
        let test = Fixture::new();
        let editor = test.editor();
        let set = |count| {
            editor
                .behavior
                .set(crate::editor::settings::pages::Behavior {
                    recent_project_count: count,
                    should_close_on_esc: true,
                    ..editor.behavior.get()
                });
            test.ui.tick();
        };
        let dialog = editor.open_settings().unwrap();
        let apply = dialog.select(".__apply-button__").remove(0);
        assert!(!apply.is_active());
        set(3);
        assert!(apply.is_active() && !editor.settings.file.exists());
        press(&test.ui, ".__cancel-button__");
        assert_eq!(
            (editor.behavior.get().recent_project_count, test.dialogs()),
            (10, 0)
        );
        editor.open_settings();
        set(4);
        press(&test.ui, ".__apply-button__");
        assert!(editor.settings.file.exists() && !editor.settings.is_dirty());
        press(&test.ui, ".__confirm-button__");
        assert_eq!(test.dialogs(), 0);

        // The next editor has them, with an old one as the key it is now.
        let again = Fixture::in_folder(editor.options.store.clone(), Scope::new(|| {}));
        assert_eq!(again.editor().behavior.get().recent_project_count, 4);
        assert!(!again.editor().settings.is_dirty());
        again.ui.key_pressed(keys::ESCAPE, 0, NONE);
        assert_eq!(again.desktop.closed_screens.get(), 1);
    }

    #[test]
    fn files_are_asked_for_in_a_dialog() {
        let test = Fixture::new();
        let editor = test.editor();
        test.new_project();
        editor.command("save");
        assert_eq!(test.dialogs(), 1);
        press(&test.ui, ".__confirm-button__");
        let file = editor.project().unwrap().file.unwrap();
        assert!(file.ends_with("new.ui") && file.is_file());
        assert!(editor.ask_for_project());
        test.ui.settle();
        let field = test.ui.select("text-field").pop().unwrap();
        of::<TextField>(&field).set_value(file.display().to_string(), true);
        press(&test.ui, ".__confirm-button__");
        assert_eq!(
            (test.dialogs(), editor.project().unwrap().file),
            (0, Some(file))
        );
        test.element.remove_self();
        assert!(!editor.ask_for_project() && editor.open_settings().is_none());
    }

    #[test]
    fn the_browser_goes_back_to_the_folder_of_a_project() {
        use crate::editor::browser::AssetBrowser;
        use crate::editor::resource::{ResourceHost, library::Resources};
        let test = Fixture::new();
        let (kit, mut options) = (test.bench.tools.clone(), test.editor().options.clone());
        let folder = options.store.projects_folder().join("mine");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.ui");
        fs::write(&file, r#"{"data": {}}"#).unwrap();
        let host: Rc<dyn ResourceHost> = Rc::new(());
        let files = Rc::clone(options.store.files());
        let browser = AssetBrowser::new(
            &kit,
            &host,
            &files,
            Resources::default(),
            Path::new("ldlib2"),
        );
        let browser = kit.element(browser);
        options.browser = Rc::new(browser.clone());
        let element = kit.element(Editor::new(&kit, options));
        test.ui.root().add_child(&element);
        assert!(element.is_ancestor_of(&browser));
        let (editor, browser): (&Editor, &AssetBrowser) = (of(&element), of(&browser));
        let first = browser.folder();
        assert!(editor.open_project(&file) && browser.folder() == first);
        assert!(browser.open(&folder));
        editor.save_project(None, false);
        editor.close_project(None);
        assert!(editor.project().is_none() && browser.open(&first));
        editor.open_project(&file);
        assert_eq!(browser.folder(), folder);
    }

    #[test]
    fn a_second_project_can_have_an_editor_of_its_own() {
        let test = Fixture::new();
        let (kit, options) = (test.bench.tools.clone(), test.editor().options.clone());
        let host = Rc::clone(&options.host);
        let make = move || Editor::new(&kit, options.clone());
        let window = EditorWindow::new(&test.bench.tools, &host, make);
        let window = test.bench.tools.element(window);
        test.element.remove_self();
        test.ui.root().add_child(&window);
        let own: &EditorWindow = of(&window);
        let load = || {
            let current = own.current().unwrap();
            let editor: &Editor = of(&current);
            let kind = Rc::clone(&editor.options.project_types[0]);
            editor.load_project(&kind, kind.new_project(), None);
        };
        load();
        load();
        press(&test.ui, ".__confirm-button__");
        assert_eq!(own.editors().len(), 2);
        assert!(
            own.editors()
                .iter()
                .all(|editor| of::<Editor>(editor).project().is_some())
        );
        load();
        press(&test.ui, ".__reject-button__");
        press(&test.ui, ".__cancel-button__");
        assert_eq!((own.editors().len(), test.dialogs()), (2, 0));
        // The whole window asks about each, and goes with the last.
        own.close_window();
        press(&test.ui, ".__reject-button__");
        assert_eq!(own.editors().len(), 1);
        press(&test.ui, ".__reject-button__");
        assert_eq!(
            (own.editors().len(), test.desktop.closed_screens.get()),
            (0, 1)
        );
    }
}
