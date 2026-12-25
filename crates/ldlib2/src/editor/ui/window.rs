//! `EditorWindow` and `EditorOsWindow` — editors side by side in one window, and where that window is.
//!
//! # What a window is without a framebuffer
//!
//! An element. [`EditorWindow`] fills the UI it is in, or is a box in it that is dragged by the bar of its
//! editor, and all of that is layout. It never asks what draws it. Being in a window of the system changes
//! two things, who moves it and who maximizes it, and for these there is an [`OsWindow`].
//!
//! So `EditorOsWindow` and `ModularUIWindow` are not here, and `mod-ldlib2` brings them, as an
//! [`EditorHost`]:
//!
//! | It implements | By |
//! |---|---|
//! | [`EditorHost::open_window`] | opening a window with a surface, and running a [`ModularUI`](crate::gui::ui::widget::ModularUI) whose root is [`WindowRequest::root`], with the stylesheets of the one the editor is in. Both windows are drawn, ticked and given their input by the host |
//! | [`OsWindow`] | the window: its place in pixels of the desktop, its GUI scale, closing it |
//! | [`EditorHost::show_screen`], [`EditorHost::close_screen`] | the screen in the game's own window, or its menu for the recipe viewers. It notes the GUI scale there is before the first, and puts that back when the screen goes, however it goes |
//! | [`AppearanceHost`] | themes, fonts and the scale of the game's window. Its two methods about windows are not asked, for the answer is [`EditorWindow::os_window`] |
//!
//! `()` has none of it. Then there is only the UI the editor was put in, and nothing here fails.
//!
//! # Whose scale it is
//!
//! The scale of the game's window is the player's. An editor may have one of its own, and it is a tenant with
//! that: it has it in a window of its own always, and in the game's only while it is on the screen there. So the
//! shell applies it after it was [shown](EditorHost::show_screen) and never before, the host notes the player's
//! when it shows a screen and gives it back when that goes, and neither has to know of the other. In Java the
//! window does both, and notes the player's when it is made: what they pick while an editor is minimized is lost
//! when that closes.
//!
//! Of several editors in a window it is the scale of the one in front. One without its own leaves the game's as the
//! one before it had it, for only the host knows the player's.
//!
//! An editor in no UI applies none, see [`apply_scale`](crate::editor::settings::pages::AppearanceSettings::apply_scale).
//!
//! # Minimized
//!
//! `MINIMIZED_WINDOWS` is a static map. Here the windows of a game are an [`EditorWindows`], which knows them
//! by their ids: those that are put away, which it holds, and those that are open.
//!
//! # Deviations
//!
//! - What is remembered about the window is written to the settings at once. In Java it is there until the
//!   game ends, unless something else is saved.
//! - A window that was resized is as large when it is restored again. In Java it is 300 by 200.
//! - The maximize button is asked for in every tick and not in every frame.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glam::Vec2;
use taffy::{AlignItems, FlexDirection, Position};

use super::floating::Placement;
use super::shell::Editor;
use crate::editor::settings::pages::AppearanceHost;
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::keywords::{Horizontal, TextWrap, Vertical};
use crate::gui::ui::elements::skin::{icon, texture};
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::{Own, Toolkit, bind_source, method, set_displayed};
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::Length;
use crate::gui::ui::util::{BorderResize, ResizeHandle, WindowDragHelper};
use crate::gui::ui::widget::{EventKind, UIElement, WeakUIElement, Widget};
use crate::nodegraph::gui::area::Area;

const FULL: Length = Length::Percent(100.0);
/// How far in from its edge it can be grabbed.
const BORDER: f32 = 4.0;
/// The least it is made by that.
const LEAST_SIZE: Vec2 = Vec2::new(200.0, 150.0);
/// `windowLeft`, `windowTop`, `windowWidth` and `windowHeight`, from the middle of the screen.
const FIRST_PLACE: (Vec2, Vec2) = (Vec2::new(-150.0, -100.0), Vec2::new(300.0, 200.0));
/// How high the strip of editors is, and how far down.
const STRIP: (f32, f32) = (14.0, 15.0);

// ---- the host ----

/// What the shell asks for when something should be in a window of the system: `ModularUIWindow.open`.
pub struct WindowRequest {
    /// The element that is all there is in it.
    pub root: UIElement,
    /// `setDragArea` — the part the window is moved by. Buttons in it are still buttons.
    pub drag_area: Option<UIElement>,
    /// `setTitle`.
    pub title: Text,
    /// Where it was last.
    pub placement: Option<Placement>,
    /// What it comes off, in the space of the UI that is in now. For a window that was never open: it goes
    /// there, a little aside. Only the host knows where on the desktop that is.
    pub over: Option<Area>,
    /// `onCloseRequested` — to be called when the user wants it closed. The window stays until it is told to
    /// [`close`](OsWindow::close), for there may be something to ask in it.
    pub on_close: Rc<dyn Fn()>,
}

/// `ModularUIWindow` — a window of the system, as far as the shell cares.
pub trait OsWindow {
    /// `close`. What is in it is taken out before.
    fn close(&self);

    /// `restoredBounds` and `getGuiScaleSetting`. The place is on the desktop, and in pixels.
    fn placement(&self) -> Placement;

    /// `setGuiScale`.
    fn set_scale(&self, _scale: i32) {}

    /// `getMaxGuiScale`.
    fn max_scale(&self) -> i32 {
        0
    }

    /// `isMaximized`.
    fn is_maximized(&self) -> bool {
        false
    }

    /// `toggleMaximized`.
    fn toggle_maximized(&self) {}

    /// `setTitle`.
    fn set_title(&self, _title: &Text) {}

    /// `setDragArea`.
    fn set_drag_area(&self, _area: &UIElement) {}

    /// `window().focus()`.
    fn focus(&self) {}
}

/// `OsWindowManager`, `ModularUIScreen` and the rest of what an editor asks of whoever has windows. See
/// [the module](self) for what to do in which.
pub trait EditorHost: AppearanceHost {
    /// `ModularUIWindow.open`. `None` when there can be no window, and then nothing has changed.
    fn open_window(&self, _request: WindowRequest) -> Option<Rc<dyn OsWindow>> {
        None
    }

    /// `OsWindowManager.isAvailable`.
    fn has_windows(&self) -> bool {
        false
    }

    /// `hostAsScreen` and `gameWindowReopener` — shows an editor window in the game's own. The GUI scale there
    /// is now is the player's, and the editor may set another as soon as this returns.
    fn show_screen(&self, _root: &UIElement) {}

    /// `Screen.onClose` — takes that away again, and gives the player their GUI scale back.
    fn close_screen(&self) {}
}

impl EditorHost for () {}

// ---- all of them ----

/// `MINIMIZED_WINDOWS` and `ModularUIWindow.openWindows` — the editor windows there are, by their ids.
#[derive(Default)]
pub struct EditorWindows {
    known: RefCell<Vec<(String, WeakUIElement)>>,
    /// Those that are put away.
    minimized: RefCell<Vec<(String, UIElement)>>,
}

impl EditorWindows {
    /// `isMinimized` — whether the window of that id is put away.
    pub fn is_minimized(&self, id: &str) -> bool {
        self.minimized.borrow().iter().any(|(other, _)| other == id)
    }

    /// `open` — the window of that id: the one that was put away, or else a new one with an editor of `make`.
    pub fn open(
        self: &Rc<Self>,
        kit: &Toolkit,
        host: &Rc<dyn EditorHost>,
        id: &str,
        make: impl Fn() -> Editor + 'static,
    ) -> UIElement {
        let put_away = {
            let mut minimized = self.minimized.borrow_mut();
            let place = minimized.iter().position(|(other, _)| other == id);
            place.map(|place| minimized.remove(place).1)
        };
        if let Some(element) = put_away {
            if let Some(window) = element.widget::<EditorWindow>() {
                window.restore_if_it_was();
            }
            return element;
        }
        let window = EditorWindow {
            id: Some((id.to_owned(), Rc::clone(self))),
            ..EditorWindow::new(kit, host, make)
        };
        let element = kit.element(window);
        let mut known = self.known.borrow_mut();
        known.retain(|(other, window)| other != id && window.upgrade().is_some());
        known.push((id.to_owned(), element.downgrade()));
        element
    }

    /// `show` — opens it, and shows it where it was last. `None` when it is in a window of its own already,
    /// which is brought to the front.
    pub fn show(
        self: &Rc<Self>,
        kit: &Toolkit,
        host: &Rc<dyn EditorHost>,
        id: &str,
        make: impl Fn() -> Editor + 'static,
    ) -> Option<UIElement> {
        let known = {
            let known = self.known.borrow();
            let known = known.iter().find(|(other, _)| other == id);
            known.and_then(|(_, window)| window.upgrade())
        };
        let open = known.as_ref().and_then(UIElement::widget::<EditorWindow>);
        if let Some(window) = open.and_then(EditorWindow::os_window) {
            window.focus();
            return None;
        }
        let element = self.open(kit, host, id, make);
        element.widget::<EditorWindow>()?.show();
        Some(element)
    }
}

// ---- one of them ----

/// `EditorWindow`. A widget.
pub struct EditorWindow {
    kit: Toolkit,
    own: Own,
    host: Rc<dyn EditorHost>,
    /// `windowID`, and where that is known. One without cannot be minimized, for nobody would find it again.
    id: Option<(String, Rc<EditorWindows>)>,
    make: Rc<dyn Fn() -> Editor>,
    /// `window` — the box that is moved.
    pub frame: UIElement,
    /// `editorButtonContainer` — a button for each editor, when there are several.
    pub tabs: UIElement,
    /// `editorContainer`.
    pub content: UIElement,
    /// `editors`, with the button of each. The last is the newest.
    editors: RefCell<Vec<(UIElement, UIElement)>>,
    current: RefCell<Option<UIElement>>,
    is_maximized: Cell<bool>,
    place: Cell<(Vec2, Vec2)>,
    os: RefCell<Option<Rc<dyn OsWindow>>>,
    /// `rehosting` — it leaves its UI to be in another, and nothing in it ends.
    is_moving: Cell<bool>,
    /// `restoreWhenBackInGameWindow`.
    was_restored: Cell<bool>,
}

impl EditorWindow {
    /// `new EditorWindow(editorCreator)` — with one editor of `make`, which also makes the one a second
    /// project is opened in: `createNewEditorInstance`.
    pub fn new(
        kit: &Toolkit,
        host: &Rc<dyn EditorHost>,
        make: impl Fn() -> Editor + 'static,
    ) -> Self {
        let frame = kit.part("__editor-window__");
        frame.layout().width(FULL).height(FULL);
        let content = kit.part("__editor-window_editor-container__");
        content.layout().width(FULL).flex(Some(1.0));
        let tabs = kit.part("__editor-window_editor-button-container__");
        let layout = tabs.layout();
        layout.flex_direction(FlexDirection::Row).gap_all(1.0);
        layout.position_type(Position::Absolute);
        layout.top(STRIP.1).height(STRIP.0).width(FULL);
        tabs.style().set_background(texture("#ff000000"));
        set_displayed(&tabs, false);
        frame.add_child(&content);
        frame.add_child(&tabs);
        Self {
            kit: kit.clone(),
            own: Own::default(),
            host: Rc::clone(host),
            id: None,
            make: Rc::new(make),
            frame,
            tabs,
            content,
            editors: RefCell::default(),
            current: RefCell::default(),
            is_maximized: Cell::new(true),
            place: Cell::new(FIRST_PLACE),
            os: RefCell::default(),
            is_moving: Cell::new(false),
            was_restored: Cell::new(false),
        }
    }

    // ---- editors ----

    /// `getEditors`, the oldest first.
    pub fn editors(&self) -> Vec<UIElement> {
        let editors = self.editors.borrow();
        editors.iter().map(|(editor, _)| editor.clone()).collect()
    }

    /// `getCurrentEditor`. There is one until the last is closed.
    pub fn current(&self) -> Option<UIElement> {
        self.current.borrow().clone()
    }

    /// `createNewEditor` — another one, which is shown.
    pub fn create_editor(&self) -> Option<UIElement> {
        let own = self.own.get()?;
        let element = self.kit.element((self.make)());
        let editor = element.widget::<Editor>()?;
        editor.set_window(Some(&own));
        self.add_buttons(&own, editor);
        let is_dragged = {
            let (own, element) = (own.downgrade(), element.downgrade());
            move || {
                let own = own.upgrade();
                let window = own.as_ref().and_then(UIElement::widget::<Self>);
                // Its bar stays with the editor, which may be in another window by now.
                window.is_some_and(|window| {
                    let is_here = element
                        .upgrade()
                        .is_some_and(|e| window.editors().contains(&e));
                    is_here && !window.is_maximized.get() && window.os_window().is_none()
                })
            }
        };
        WindowDragHelper::set_drag_move(
            &editor.title_space,
            &self.frame,
            move |_| is_dragged(),
            |_| {},
        );
        editor.title_space.on(
            EventKind::DoubleClick,
            method(&own, |window: &Self, _| window.toggle_maximized()),
        );
        let button = self.editor_button(&own, &element);
        self.tabs.add_child(&button);
        self.content.add_child(&element);
        self.editors.borrow_mut().push((element.clone(), button));
        self.show_editor(&element);
        Some(element)
    }

    fn add_buttons(&self, own: &UIElement, editor: &Editor) {
        type Press = fn(&EditorWindow);
        let has_id = self.id.is_some();
        let buttons: [(&str, bool, Press); 3] = [
            ("__editor_host-toggle__", true, |window| {
                if window.os_window().is_some() {
                    window.dock_into_game();
                } else {
                    window.pop_out();
                }
            }),
            ("__editor_minimize__", has_id, |window| {
                window.minimize();
            }),
            ("__editor_maximize__", true, Self::toggle_maximized),
        ];
        let shown = buttons.into_iter().filter(|(_, is_there, _)| *is_there);
        for (index, (class, _, press)) in shown.enumerate() {
            let element = self.kit.element(Button::new(&self.kit));
            element.add_class(class);
            element.add_class("__white_icon__");
            element.layout().height(12.0);
            if let Some(button) = element.widget::<Button>() {
                button
                    .show_text(false)
                    .add_icon(icon("window_minimize"), true);
                button.on_click(method(own, move |window: &Self, _| press(window)));
            }
            editor.buttons.add_child_at(&element, index);
        }
    }

    /// Has the buttons say what they do now.
    fn refresh(&self) {
        let Some(current) = self.current() else {
            return;
        };
        let is_own = self.os_window().is_some();
        let has_all = self.is_showing_maximized();
        let paint = |class: &str, name: &str| {
            let button = current.select(class);
            let picture = button
                .first()
                .and_then(|button| button.children().first().cloned());
            if let Some(picture) = picture {
                picture.style().set_background(icon(name));
            }
            button.first().cloned()
        };
        let maximize = if has_all {
            "window_restore"
        } else {
            "window_maximize"
        };
        paint(".__editor_maximize__", maximize);
        let toggle = paint(
            ".__editor_host-toggle__",
            if is_own { "screen" } else { "float" },
        );
        if let Some(toggle) = toggle {
            let tip = if is_own {
                "editor.window.dock_into_game"
            } else {
                "editor.window.open_in_window"
            };
            toggle.style().set_tooltips(vec![tip.to_owned()]);
            set_displayed(&toggle, is_own || self.host.has_windows());
        }
        if let (Some(os), Some(editor)) = (self.os_window(), current.widget::<Editor>()) {
            os.set_title(&editor.title());
        }
    }

    /// `createEditorButton`.
    fn editor_button(&self, own: &UIElement, element: &UIElement) -> UIElement {
        let button = self.kit.part("__editor-window_editor-button__");
        let layout = button.layout();
        layout.flex_direction(FlexDirection::Row).height(FULL);
        layout.align_items(Some(AlignItems::Center)).flex(Some(1.0));
        let title = self.kit.element(TextElement::new(&self.kit));
        title.layout().height(FULL).flex(Some(1.0));
        let style = title.style();
        style.set(P::VERTICAL_ALIGN, Vertical::Center);
        style.set(P::HORIZONTAL_ALIGN, Horizontal::Center);
        style.set(P::TEXT_WRAP, TextWrap::HoverRoll);
        style.set_overflow_visible(false);
        let titled = element.downgrade();
        bind_source::<TextElement>(&title, move || {
            let editor = titled.upgrade();
            let editor = editor.as_ref().and_then(UIElement::widget::<Editor>);
            editor.map(Editor::title).unwrap_or_default()
        });
        button.add_child(&title);
        let cross = self.kit.element(Button::new(&self.kit));
        cross.add_class("__editor-window_editor-close__");
        cross
            .layout()
            .height(9.0)
            .aspect_ratio(Some(1.0))
            .margin_right(2.0);
        let style = cross.style();
        for look in [
            P::BASE_BACKGROUND,
            P::HOVER_BACKGROUND,
            P::PRESSED_BACKGROUND,
        ] {
            style.set(look, icon("close"));
        }
        let shown = element.downgrade();
        if let Some(widget) = cross.widget::<Button>() {
            let closed = element.downgrade();
            widget.show_text(false);
            widget.on_click(method(own, move |window: &Self, event| {
                event.stop_propagation();
                if let Some(element) = closed.upgrade()
                    && let Some(editor) = element.widget::<Editor>()
                {
                    window.show_editor(&element);
                    editor.exit(None);
                }
            }));
        }
        button.add_child(&cross);
        button.on(
            EventKind::MouseDown,
            method(own, move |window: &Self, _| {
                if let Some(element) = shown.upgrade() {
                    window.show_editor(&element);
                }
            }),
        );
        button
    }

    /// `showEditor`. False when it is not one of these.
    pub fn show_editor(&self, element: &UIElement) -> bool {
        let editors = self.editors.borrow().clone();
        if !editors.iter().any(|(editor, _)| editor == element) {
            return false;
        }
        self.current.replace(Some(element.clone()));
        let is_several = editors.len() > 1;
        set_displayed(&self.tabs, is_several);
        for (editor, button) in &editors {
            let is_current = editor == element;
            set_displayed(editor, is_current);
            let (now, before, look) = if is_current {
                (
                    "__editor-window_active__",
                    "__editor-window_inactive__",
                    "#ff5a4a78",
                )
            } else {
                (
                    "__editor-window_inactive__",
                    "__editor-window_active__",
                    "#ff222222",
                )
            };
            button.add_class(now).remove_class(before);
            button.style().set_background(texture(look));
            if let Some(editor) = editor.widget::<Editor>() {
                // Under the strip of them.
                let margin = if is_several { STRIP.0 } else { 0.0 };
                editor.area.layout().margin_top(margin);
                if let (Some(os), true) = (self.os_window(), is_current) {
                    os.set_drag_area(&editor.title_space);
                }
            }
        }
        self.refresh();
        self.apply_scale();
        true
    }

    /// `removeEditor`, without asking about its project: that is [`Editor::exit`]. With the last one the
    /// window goes. False when it is not one of these.
    pub fn remove_editor(&self, element: &UIElement) -> bool {
        let removed = {
            let mut editors = self.editors.borrow_mut();
            let place = editors.iter().position(|(editor, _)| editor == element);
            place.map(|place| editors.remove(place))
        };
        let Some((editor, button)) = removed else {
            return false;
        };
        button.remove_self();
        if let Some(editor) = editor.widget::<Editor>() {
            editor.set_window(None);
        }
        let last = self
            .editors
            .borrow()
            .last()
            .map(|(editor, _)| editor.clone());
        if last.is_none() {
            // What is remembered of the window is in the settings of an editor.
            self.hide(editor.widget::<Editor>());
        }
        editor.remove_self();
        self.current.replace(None);
        if let Some(last) = last {
            self.show_editor(&last);
        }
        true
    }

    /// `closeWindow` — closes one editor after the other, and asks about each. It ends when one stays.
    pub fn close_window(&self) {
        let (Some(own), Some(current)) = (self.own.get(), self.current()) else {
            return;
        };
        let own = own.downgrade();
        if let Some(editor) = current.widget::<Editor>() {
            editor.exit(Some(Rc::new(move |_| {
                let own = own.upgrade();
                if let Some(window) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    window.close_window();
                }
            })));
        }
    }

    // ---- where it is ----

    /// `getOsWindow` — the window of the system it is in, if it is in one of its own.
    pub fn os_window(&self) -> Option<Rc<dyn OsWindow>> {
        self.os.borrow().clone()
    }

    /// Whether it leaves its UI and nothing in it ends: it is on its way to another, or put away.
    pub(super) fn is_kept(&self) -> bool {
        let is_minimized = |(id, windows): &(String, Rc<EditorWindows>)| windows.is_minimized(id);
        self.is_moving.get() || self.id.as_ref().is_some_and(is_minimized)
    }

    /// Changes what the settings of the editor say about the window.
    fn remember(&self, editor: Option<&Editor>, is_own: bool, placement: Option<Placement>) {
        let Some(editor) = editor else {
            return;
        };
        let Some(page) = editor.appearance() else {
            return;
        };
        let mut appearance = page.get();
        appearance.prefer_os_window = is_own;
        if let Some(placement) = placement {
            appearance = appearance.with_window(placement.position(), placement.size());
        }
        page.set(appearance);
        if is_own == self.os_window().is_some() {
            editor.save_settings();
        } else {
            // It is closed or put away. Applied now, its scale would be the game's.
            editor.write_settings();
        }
    }

    /// Takes the window of the system down. Where it was is remembered with `editor`.
    fn leave_os_window(&self, editor: Option<&Editor>, is_own: bool) -> bool {
        let Some(os) = self.os.take() else {
            return false;
        };
        let placement = os.placement();
        os.close();
        // After it is closed: with the editor still in a UI, the settings would open another.
        self.remember(editor, is_own, Some(placement));
        true
    }

    /// `show` — in a window of its own when it was last, and else in the game's.
    pub fn show(&self) {
        if self.os_window().is_some() {
            return;
        }
        let current = self.current();
        let editor = current.as_ref().and_then(UIElement::widget::<Editor>);
        let page = editor.and_then(Editor::appearance);
        let is_own = page.is_some_and(|page| page.get().prefer_os_window);
        if !(is_own && self.pop_out())
            && let Some(own) = self.own.get()
        {
            self.host.show_screen(&own);
            self.apply_scale();
        }
    }

    /// `backInGameWindow` — what it is in now is at the scale of its editor.
    fn apply_scale(&self) {
        let current = self.current();
        let editor = current.as_ref().and_then(UIElement::widget::<Editor>);
        if let Some(page) = editor.and_then(Editor::appearance) {
            page.apply_scale();
        }
    }

    /// `popOutToOsWindow` — moves it into a window of its own. False when there can be none, and then nothing
    /// has moved.
    pub fn pop_out(&self) -> bool {
        if self.os_window().is_some() {
            return true;
        }
        let (Some(own), Some(current)) = (self.own.get(), self.current()) else {
            return false;
        };
        let Some(editor) = current
            .widget::<Editor>()
            .filter(|_| self.host.has_windows())
        else {
            return false;
        };
        let was_shown = own.ui().is_some();
        let was_restored = !self.is_maximized.get();
        // It is all of its own window. A box in that would be a window in a window.
        self.maximize();
        let page = editor.appearance().map(|page| page.get());
        let placement = page.and_then(|page| {
            let (at, size) = page.window()?;
            Some(Placement::new(at, size, page.screen_scale))
        });
        let closing = own.downgrade();
        let request = WindowRequest {
            root: own.clone(),
            drag_area: Some(editor.title_space.clone()),
            title: editor.title(),
            placement,
            over: None,
            on_close: Rc::new(move || {
                let own = closing.upgrade();
                if let Some(window) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    window.close_window();
                }
            }),
        };
        self.is_moving.set(true);
        let os = self.host.open_window(request);
        let is_open = os.is_some();
        if is_open {
            self.os.replace(os);
            // Only now, for without a window it would be nowhere.
            if was_shown {
                self.host.close_screen();
            }
        }
        self.is_moving.set(false);
        if is_open {
            self.was_restored.set(was_restored);
            self.remember(Some(editor), true, None);
            self.apply_scale();
        } else if was_restored {
            self.restore();
        }
        self.refresh();
        is_open
    }

    /// `dockIntoGameWindow` — moves it back into the game's. False when it is there.
    pub fn dock_into_game(&self) -> bool {
        let (Some(own), Some(current)) = (self.own.get(), self.current()) else {
            return false;
        };
        if self.os_window().is_none() {
            return false;
        }
        self.is_moving.set(true);
        self.host.show_screen(&own);
        self.leave_os_window(current.widget(), false);
        self.is_moving.set(false);
        self.apply_scale();
        self.restore_if_it_was();
        self.refresh();
        true
    }

    /// The other half of `backInGameWindow` — makes it the box again that it was before it had a window of its
    /// own.
    fn restore_if_it_was(&self) {
        if self.was_restored.replace(false) {
            self.restore();
        }
    }

    /// `hideHost` — takes down whatever it is shown in.
    fn hide(&self, editor: Option<&Editor>) {
        if !self.leave_os_window(editor, true)
            && self.own.get().is_some_and(|own| own.ui().is_some())
        {
            self.host.close_screen();
        }
    }

    /// `minimizeWindow` — puts it away, to be [opened](EditorWindows::open) again. False without an id, or
    /// when it is already.
    pub fn minimize(&self) -> bool {
        let (Some(own), Some((id, windows))) = (self.own.get(), &self.id) else {
            return false;
        };
        if windows.is_minimized(id) {
            return false;
        }
        windows.minimized.borrow_mut().push((id.clone(), own));
        let current = self.current();
        self.hide(current.as_ref().and_then(UIElement::widget));
        true
    }

    // ---- how large ----

    /// `isMaximized` — whether it fills the UI it is in.
    pub fn is_maximized(&self) -> bool {
        self.is_maximized.get()
    }

    /// `isShowingMaximized` — the same, and for a window of its own whether that fills the screen.
    pub fn is_showing_maximized(&self) -> bool {
        let os = self.os_window();
        os.map_or(self.is_maximized.get(), |os| os.is_maximized())
    }

    /// `toggleMaximized`.
    pub fn toggle_maximized(&self) {
        match self.os_window() {
            Some(os) => os.toggle_maximized(),
            None if self.is_maximized.get() => self.restore(),
            None => self.maximize(),
        }
        self.refresh();
    }

    /// The root of a UI is as large as this from then on, and in the middle.
    fn reinit(&self) {
        if let Some(own) = self.own.get()
            && let Some(ui) = own.ui().filter(|ui| *ui.root() == own)
        {
            ui.init(ui.screen());
        }
    }

    /// `maximizeWindow`.
    pub fn maximize(&self) {
        let Some(own) = self.own.get().filter(|_| !self.is_maximized.replace(true)) else {
            return;
        };
        if self.frame.size() != Vec2::ZERO {
            self.place.set((self.frame.location(), self.frame.size()));
        }
        own.layout().width(FULL).height(FULL);
        let layout = self.frame.layout();
        layout.position_type(Position::Relative);
        layout.left(0.0).top(0.0).padding_all(0.0);
        layout.width(FULL).height(FULL);
        self.reinit();
    }

    /// `retoreWindow` — makes it a box that can be moved and resized. Not in a window of its own.
    pub fn restore(&self) {
        let own = self.own.get().filter(|_| self.os_window().is_none());
        let Some(own) = own.filter(|_| self.is_maximized.replace(false)) else {
            return;
        };
        // The box is beside it. What it takes itself a recipe viewer keeps clear of.
        own.layout().width(1.0).height(1.0);
        let (at, size) = self.place.get();
        let layout = self.frame.layout();
        layout.position_type(Position::Absolute);
        layout.left(at.x).top(at.y).padding_all(3.0);
        layout.width(size.x).height(size.y);
        self.reinit();
    }

    /// `drawBackgroundAdditional` — the edge that is under the pointer.
    pub fn resize_handle(&self) -> Option<ResizeHandle> {
        let ui = self.own.get()?.ui()?;
        let can = !self.is_maximized.get() && !ui.is_dragging();
        let all = &ResizeHandle::ALL;
        WindowDragHelper::detect_resize_handle(&self.frame, ui.pointer(), BORDER, all)
            .filter(|_| can)
    }
}

impl Widget for EditorWindow {
    fn element_name(&self) -> &str {
        "editor-window"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.layout().width(FULL).height(FULL);
        element.add_child(&self.frame);
        let limits = BorderResize {
            border: BORDER,
            min_size: LEAST_SIZE,
            max_size: Vec2::MAX,
            handles: ResizeHandle::ALL.to_vec(),
        };
        let own = element.downgrade();
        let can_start = move |_: &crate::gui::ui::widget::UIEvent| {
            let own = own.upgrade();
            let window = own.as_ref().and_then(UIElement::widget::<Self>);
            window.is_some_and(|window| !window.is_maximized.get())
        };
        let frame = &self.frame;
        WindowDragHelper::set_border_resize(frame, frame, limits, can_start, |_, _| true, |_| {});
        element.on(
            EventKind::Tick,
            method(element, |own: &Self, _| own.refresh()),
        );
        self.create_editor();
    }
}

#[cfg(test)]
pub(super) mod tests {
    use glam::IVec2;

    use super::super::area::tests::press;
    use super::super::shell::EditorOptions;
    use super::super::store::tests::{Kind, scratch};
    use super::*;
    use crate::gui::ui::elements::fixture::{Bench, drag, of};
    use crate::gui::ui::widget::{ModularUI, UI};
    use crate::math::Size;
    use crate::utils::scope::Scope;
    use std::time::Instant;

    /// A desktop: windows of the system, each with a UI that runs, and the game's screen.
    #[derive(Default)]
    pub struct Desktop {
        pub is_full: Cell<bool>,
        pub windows: RefCell<Vec<Rc<TestWindow>>>,
        pub screen: RefCell<Option<ModularUI>>,
        pub closed_screens: Cell<usize>,
    }

    pub struct TestWindow {
        pub ui: RefCell<Option<ModularUI>>,
        pub placement: Cell<Placement>,
        pub over: Option<Area>,
        pub on_close: Rc<dyn Fn()>,
        pub is_maximized: Cell<bool>,
        pub title: RefCell<Text>,
        pub focused: Cell<usize>,
    }

    /// `host` as the shell has it.
    #[derive(Clone, Default)]
    pub struct TestHost(pub Rc<Desktop>);

    impl AppearanceHost for TestHost {
        fn max_scale(&self) -> i32 {
            3
        }
    }

    fn run(root: &UIElement) -> ModularUI {
        let ui = ModularUI::new(UI::new(root.clone(), Vec::new()), Instant::now());
        ui.init(Size::of(400, 300));
        ui
    }

    impl EditorHost for TestHost {
        fn open_window(&self, request: WindowRequest) -> Option<Rc<dyn OsWindow>> {
            if !self.has_windows() {
                return None;
            }
            let first = Placement::new(IVec2::new(10, 20), IVec2::new(640, 480), 2);
            let window = Rc::new(TestWindow {
                ui: RefCell::new(Some(run(&request.root))),
                placement: Cell::new(request.placement.unwrap_or(first)),
                over: request.over,
                on_close: request.on_close,
                is_maximized: Cell::new(false),
                title: RefCell::new(request.title),
                focused: Cell::new(0),
            });
            self.0.windows.borrow_mut().push(Rc::clone(&window));
            Some(window)
        }

        fn has_windows(&self) -> bool {
            !self.0.is_full.get()
        }

        fn show_screen(&self, root: &UIElement) {
            self.0.screen.replace(Some(run(root)));
        }

        fn close_screen(&self) {
            self.0.closed_screens.set(self.0.closed_screens.get() + 1);
            if let Some(ui) = self.0.screen.take() {
                ui.close();
            }
        }
    }

    impl OsWindow for TestWindow {
        fn close(&self) {
            if let Some(ui) = self.ui.take() {
                ui.close();
            }
        }

        fn placement(&self) -> Placement {
            self.placement.get()
        }

        fn set_scale(&self, scale: i32) {
            self.placement.set(Placement {
                scale,
                ..self.placement.get()
            });
        }

        fn max_scale(&self) -> i32 {
            4
        }

        fn is_maximized(&self) -> bool {
            self.is_maximized.get()
        }

        fn toggle_maximized(&self) {
            self.is_maximized.set(!self.is_maximized.get());
        }

        fn set_title(&self, title: &Text) {
            self.title.replace(title.clone());
        }

        fn focus(&self) {
            self.focused.set(self.focused.get() + 1);
        }
    }

    struct Fixture {
        bench: Bench,
        host: Rc<dyn EditorHost>,
        desktop: Rc<Desktop>,
        options: EditorOptions,
        windows: Rc<EditorWindows>,
        _scope: Scope<'static>,
    }

    impl Fixture {
        fn new() -> Self {
            let bench = Bench::new();
            let (store, _, scope) = scratch();
            let host = TestHost::default();
            let desktop = Rc::clone(&host.0);
            let host: Rc<dyn EditorHost> = Rc::new(host);
            let options = EditorOptions {
                host: Rc::clone(&host),
                project_types: vec![Rc::new(Kind("ui", ".ui"))],
                ..EditorOptions::new("test", store)
            };
            Self {
                bench,
                host,
                desktop,
                options,
                windows: Rc::default(),
                _scope: scope,
            }
        }

        fn show(&self) -> Option<UIElement> {
            let (kit, options) = (self.bench.tools.clone(), self.options.clone());
            let make = move || Editor::new(&kit, options.clone());
            self.windows
                .show(&self.bench.tools, &self.host, "a:editor", make)
        }

        fn screen(&self) -> ModularUI {
            self.desktop.screen.borrow().clone().expect("a screen")
        }
    }

    fn current(window: &EditorWindow) -> UIElement {
        window.current().unwrap()
    }

    #[test]
    fn a_window_is_a_box_that_is_moved_by_its_bar() {
        let test = Fixture::new();
        let element = test.show().unwrap();
        let (window, ui) = (of::<EditorWindow>(&element), test.screen());
        assert!(window.is_maximized());
        assert_eq!(window.frame.size(), Vec2::new(400.0, 300.0));
        // Dragging the bar moves nothing then.
        let bar = |ui: &ModularUI| {
            ui.settle();
            let bar = of::<Editor>(&current(window)).title_space.clone();
            bar.position() + bar.size() / 2.0
        };
        let at = bar(&ui);
        drag(&ui, at.into(), (at + 20.0).into());
        assert_eq!(window.frame.position(), Vec2::ZERO);
        assert_eq!(window.resize_handle(), None);

        window.toggle_maximized();
        ui.settle();
        let boxed = window.frame.rect();
        assert_eq!((boxed.width(), boxed.height()), (300, 200));
        assert!(
            (boxed.left - 50).abs() <= 1 && (boxed.up - 50).abs() <= 1,
            "in the middle"
        );
        let at = bar(&ui);
        drag(&ui, at.into(), (at + Vec2::new(30.0, -40.0)).into());
        let moved = window.frame.rect();
        assert_eq!((moved.left - boxed.left, moved.up - boxed.up), (30, -40));
        // By its corner, but not smaller than it can be used.
        let corner = Vec2::new(moved.right as f32, moved.down as f32) - 1.0;
        ui.mouse_moved(corner);
        assert_eq!(window.resize_handle(), Some(ResizeHandle::BottomRight));
        drag(
            &ui,
            corner.into(),
            (corner + Vec2::new(20.0, -900.0)).into(),
        );
        let resized = window.frame.rect();
        assert_eq!((resized.width(), resized.height()), (320, 150));

        window.toggle_maximized();
        ui.settle();
        assert_eq!(window.frame.rect().width(), 400);
        window.toggle_maximized();
        ui.settle();
        assert_eq!(window.frame.rect(), resized, "as it was");
    }

    #[test]
    fn several_editors_are_side_by_side() {
        let test = Fixture::new();
        let element = test.show().unwrap();
        let (window, ui) = (of::<EditorWindow>(&element), test.screen());
        ui.settle();
        assert!(!window.tabs.is_displayed());
        let first = current(window);
        let second = window.create_editor().unwrap();
        ui.settle();
        assert!(window.tabs.is_displayed() && !first.is_displayed());
        assert_eq!(
            (window.editors(), current(window)),
            (vec![first.clone(), second.clone()], second.clone())
        );
        press(&ui, ".__editor-window_inactive__");
        assert_eq!(current(window), first);
        assert!(!window.show_editor(&test.bench.kit.element("", "")));

        // Its cross closes it. Without a project there is nothing to ask.
        press(
            &ui,
            ".__editor-window_active__ > .__editor-window_editor-close__",
        );
        assert_eq!(
            (window.editors(), current(window)),
            (vec![second.clone()], second.clone())
        );
        assert_eq!(first.parent(), None);
        assert!(of::<Editor>(&first).window().is_none() && !window.remove_editor(&first));
        ui.settle();
        assert!(!window.tabs.is_displayed());
        // And with the last the window goes.
        press(&ui, ".__editor_close__");
        assert!(window.current().is_none() && test.desktop.screen.borrow().is_none());
        assert_eq!(test.desktop.closed_screens.get(), 1);
        window.close_window();
    }

    #[test]
    fn a_window_that_was_minimized_comes_back_as_it_was() {
        let test = Fixture::new();
        let element = test.show().unwrap();
        let window = of::<EditorWindow>(&element);
        let ui = test.screen();
        press(&ui, ".__editor_minimize__");
        assert!(test.windows.is_minimized("a:editor") && !window.minimize());
        assert!(test.desktop.screen.borrow().is_none() && element.ui().is_none());
        assert_eq!(test.show(), Some(element.clone()));
        assert!(!test.windows.is_minimized("a:editor") && element.ui().is_some());

        // One without an id has no such button.
        let (kit, options) = (test.bench.tools.clone(), test.options.clone());
        let make = move || Editor::new(&kit, options.clone());
        let alone = EditorWindow::new(&test.bench.tools, &test.host, make);
        let alone = test.bench.tools.element(alone);
        assert!(alone.select(".__editor_minimize__").is_empty());
        assert!(!of::<EditorWindow>(&alone).minimize());
        let weak = alone.downgrade();
        drop(alone);
        assert!(weak.upgrade().is_none(), "nothing holds it");
    }

    #[test]
    fn an_editor_moves_into_a_window_of_its_own_and_back() {
        let test = Fixture::new();
        let element = test.show().unwrap();
        let window = of::<EditorWindow>(&element);
        window.toggle_maximized();
        let ui = test.screen();
        ui.tick();
        press(&ui, ".__editor_host-toggle__");
        let os = test.desktop.windows.borrow()[0].clone();
        assert!(test.desktop.screen.borrow().is_none());
        let own_ui = os.ui.borrow().clone().unwrap();
        assert!(element.ui().as_ref() == Some(&own_ui) && window.is_maximized());
        window.restore();
        assert!(window.is_maximized(), "it is the window");
        window.toggle_maximized();
        assert!(os.is_maximized.get() && window.is_showing_maximized());
        // It is brought to the front, and not opened again.
        assert_eq!((test.show(), os.focused.get()), (None, 1));
        let page = of::<Editor>(&current(window)).appearance().unwrap();
        assert!(page.get().prefer_os_window);
        let mut appearance = page.get();
        appearance.screen_scale = 1;
        page.set(appearance);
        crate::editor::settings::Settings::apply(&*page);
        assert_eq!(os.placement.get().scale, 1);
        own_ui.tick();
        assert_eq!(*os.title.borrow(), of::<Editor>(&current(window)).title());

        assert!(window.dock_into_game() && !window.dock_into_game());
        assert!(os.ui.borrow().is_none() && !window.is_maximized());
        assert!(element.ui() == Some(test.screen()));
        assert!(!page.get().prefer_os_window);
        let (at, size) = page.get().window().unwrap();
        assert_eq!((at, size), (IVec2::new(10, 20), IVec2::new(640, 480)));

        // Where none can be opened, nothing moves.
        test.desktop.is_full.set(true);
        assert!(!window.pop_out() && !window.is_maximized());
        assert!(element.ui() == Some(test.screen()));
        test.desktop.is_full.set(false);
        assert!(window.pop_out());
        // The next time it opens there, and the system's own cross closes it.
        let again = test.desktop.windows.borrow()[1].clone();
        assert_eq!(again.placement.get().size(), size);
        (again.on_close)();
        assert!(again.ui.borrow().is_none() && window.current().is_none());
        assert!(test.show().is_some());
        assert_eq!(test.desktop.windows.borrow().len(), 3);
    }
}
