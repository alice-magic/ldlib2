//! `editor.ui.floating` — views that were torn off the editor.
//!
//! Java has two ways to float a view, `FloatingViewWindow` with a dock tree in a window of the system, and
//! where there are none a `Dialog` with the bare view, which has no tabs, cannot be split and is not saved.
//! Here a floating window is one thing, a [`FloatingWindow`]: a bar and a [`DockArea`] of its own. It is in a
//! window of the system when the [`EditorHost`](super::window::EditorHost) opens one, and else a panel over
//! the UI the editor is in.
//!
//! `FloatingViewManager` is the methods of [`Editor`] in this file. It moves views between two docks and
//! knows where each window was, and both are the editor's.
//!
//! # Not the panels of the node graph
//!
//! [`DockManager`](crate::nodegraph::gui::panels::DockManager) looks like the same, and what both need is
//! already in one place: moving and resizing by the edges is [`WindowDragHelper`], and staying on the screen
//! is [`UIElement::adapt_position_to_screen`]. The rest is about something else. Its panels stick to the four
//! corners of a canvas and are lists of tabs, and what is left of it for a panel that sticks to nothing is a
//! position. What is in one here is a tree of splits, which it has no word for.
//!
//! # Deviations
//!
//! - A panel can be split and is saved. The next time it is wherever there is room for it, a window or a
//!   panel again.
//! - A window that is restored is split as it was. In Java its views are tabs of one pane then.
//! - A tab can be dragged between the editor and its panels. Between windows it cannot, as in Java: the
//!   pointer is in one UI at a time.
//! - Closing the last tab closes the window at once, and not in the next frame.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glam::{IVec2, Vec2};
use serde::{Deserialize, Serialize};
use taffy::{AlignItems, FlexDirection, Position};

use super::area::DockArea;
use super::dock::{Dock, LayoutNode, Pane, Place};
use super::shell::{Editor, with_editor};
use super::window::{OsWindow, WindowRequest};
use super::{ViewId, Views};
use crate::editor::settings::pages::FOLLOW_GAME;
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::dialog::MIN_WINDOW_SIZE;
use crate::gui::ui::elements::keywords::{Horizontal, Vertical};
use crate::gui::ui::elements::skin::{self, icon, texture};
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::{Own, Toolkit, method, set_displayed};
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::util::{BorderResize, MenuBuilder, ResizeHandle, WindowDragHelper};
use crate::gui::ui::widget::{EventKind, UIElement, Widget};
use crate::nodegraph::gui::area::Area;

const FULL: Length = Length::Percent(100.0);
/// `DEFAULT_WIDTH` and `DEFAULT_HEIGHT`, for a panel half of them.
const PANEL_SIZE: Vec2 = Vec2::new(320.0, 200.0);
/// `CASCADE_STEP` — how far each is from the one before.
const CASCADE: f32 = 28.0;
/// `TITLE_BAR_HEIGHT`.
const BAR: f32 = 15.0;
/// How far in from its edge a panel can be grabbed.
const BORDER: f32 = 3.0;

// ---- files ----

/// `WindowBounds`, with the scale of what is in it. In pixels of the desktop for a window of the system, and
/// in units of the UI for a panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Placement {
    /// `x`.
    pub x: i32,
    /// `y`.
    pub y: i32,
    /// `width`.
    pub width: i32,
    /// `height`.
    pub height: i32,
    /// `guiScale`. 0 is as large as fits.
    #[serde(rename = "guiScale")]
    pub scale: i32,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            scale: FOLLOW_GAME,
        }
    }
}

impl Placement {
    /// `new WindowBounds(x, y, width, height)`.
    pub fn new(at: IVec2, size: IVec2, scale: i32) -> Self {
        Self {
            x: at.x,
            y: at.y,
            width: size.x,
            height: size.y,
            scale,
        }
    }

    /// Where its corner is.
    pub fn position(self) -> IVec2 {
        IVec2::new(self.x, self.y)
    }

    /// How large it is. Zero when nobody ever said.
    pub fn size(self) -> IVec2 {
        IVec2::new(self.width, self.height)
    }
}

/// `FloatingLayout` — a window that was open, and what was in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FloatingLayout {
    /// `x`, `y`, `width`, `height` and `guiScale`.
    #[serde(flatten)]
    pub placement: Placement,
    /// `layout`.
    #[serde(default)]
    pub layout: LayoutNode,
}

/// Of a panel, in whole units.
fn placement_of(at: Vec2, size: Vec2) -> Placement {
    Placement::new(at.round().as_ivec2(), size.round().as_ivec2(), FOLLOW_GAME)
}

/// `appendScaleMenu`, and what `ViewMenu` has — the scales there are to pick from, with the one it has now
/// ticked. `least` is [`FOLLOW_GAME`] where that means something.
pub(super) fn scale_entries(
    menu: &mut MenuBuilder,
    current: i32,
    (least, most): (i32, i32),
    pick: impl Fn(i32) + 'static,
) {
    let pick = Rc::new(pick);
    // The window may be smaller now than when that was picked.
    for scale in least..=most.max(current) {
        let name = match scale {
            FOLLOW_GAME => "editor.window.scale.follow_game".to_owned(),
            0 => "options.guiScale.auto".to_owned(),
            _ => scale.to_string(),
        };
        let mark = if scale == current {
            icon("check")
        } else {
            Texture::default()
        };
        let pick = Rc::clone(&pick);
        menu.leaf((mark, name.as_str()), move || pick(scale));
    }
}

// ---- the window ----

/// `FloatingViewRoot`, `FloatingViewWindow` and the dialog in place of one. A widget.
pub struct FloatingWindow {
    own: Own,
    /// `titleBar`, by which it is moved.
    pub title_bar: UIElement,
    /// `maximizeButton`, for a window of the system.
    pub maximize_button: UIElement,
    /// `closeButton`. What is in it goes back into the editor.
    pub close_button: UIElement,
    /// `rootWindow`, a [`DockArea`].
    pub area: UIElement,
    os: RefCell<Option<Rc<dyn OsWindow>>>,
    /// Where a panel was put, until it is laid out.
    placed: Cell<Placement>,
}

impl FloatingWindow {
    /// `new FloatingViewRoot()`.
    fn new(kit: &Toolkit, views: &Rc<Views>, title: Text) -> Self {
        let title_bar = kit.part("__floating-window_title-bar__");
        let layout = title_bar.layout();
        layout.width(FULL).height(BAR).gap_all(2.0);
        layout.flex_direction(FlexDirection::Row);
        layout.align_items(Some(AlignItems::Center));
        layout.padding_horizontal(6.0).padding_vertical(1.0);
        title_bar.style().set_background(texture("#ff000000"));
        let label = kit.element(TextElement::label(kit));
        label.layout().height(FULL).flex(Some(1.0));
        label.style().set(P::HORIZONTAL_ALIGN, Horizontal::Left);
        label.style().set(P::VERTICAL_ALIGN, Vertical::Center);
        if let Some(label) = label.widget::<TextElement>() {
            label.set_text(title);
        }
        title_bar.add_child(&label);
        let buttons = ["window_maximize", "window_close"].map(|name| {
            let element = kit.element(Button::new(kit));
            element.add_class("__white_icon__");
            element.layout().height(12.0);
            if let Some(button) = element.widget::<Button>() {
                button.show_text(false).add_icon(icon(name), true);
            }
            title_bar.add_child(&element);
            element
        });
        let [maximize_button, close_button] = buttons;
        close_button.add_class("__floating-window_close__");
        set_displayed(&maximize_button, false);
        Self {
            own: Own::default(),
            title_bar,
            maximize_button,
            close_button,
            area: kit.element(DockArea::new(kit, views, Dock::default())),
            os: RefCell::default(),
            placed: Cell::default(),
        }
    }

    /// `window.window()` — the window of the system it is in. `None` for a panel.
    pub fn os_window(&self) -> Option<Rc<dyn OsWindow>> {
        self.os.borrow().clone()
    }

    fn dock_area(&self) -> Option<&DockArea> {
        self.area.widget()
    }

    /// `views`.
    pub fn views(&self) -> Vec<ViewId> {
        self.dock_area()
            .map_or(Vec::new(), |area| area.dock().views())
    }

    /// `restoredBounds` and `getGuiScaleSetting`.
    pub fn placement(&self) -> Placement {
        let panel = || {
            let own = self.own.get().filter(|own| own.size() != Vec2::ZERO)?;
            Some(placement_of(own.location(), own.size()))
        };
        match self.os_window() {
            Some(os) => os.placement(),
            None => panel().unwrap_or(self.placed.get()),
        }
    }

    /// Makes it a panel at that place, no larger than the screen.
    fn become_panel(&self, own: &UIElement, at: Vec2, size: Vec2, screen: Vec2) {
        let least = Vec2::splat(MIN_WINDOW_SIZE);
        let size = size.max(least).min(screen);
        self.placed.set(placement_of(at, size));
        let layout = own.layout();
        layout.position_type(Position::Absolute);
        layout.left(at.x).top(at.y).width(size.x).height(size.y);
        layout.padding_all(BORDER - 1.0);
        own.style().set_z_index(1);
        // What is behind it is not to be used through it.
        own.stop_interaction_events();
        WindowDragHelper::set_drag_move(&self.title_bar, own, |event| event.button == 0, |_| {});
        let limits = BorderResize {
            border: BORDER,
            min_size: least,
            max_size: Vec2::MAX,
            handles: ResizeHandle::ALL.to_vec(),
        };
        WindowDragHelper::set_border_resize(own, own, limits, |_| true, |_, _| true, |_| {});
        // Wherever it is dragged, and however small the screen gets.
        own.on(EventKind::LayoutChanged, |event| {
            event.current.adapt_position_to_screen();
        });
    }
}

impl Widget for FloatingWindow {
    fn element_name(&self) -> &str {
        "floating-window"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.layout().width(FULL).height(FULL);
        element.style().set_background(texture(skin::RECT_SOLID));
        element.add_class("__floating-window__");
        element.add_child(&self.title_bar);
        let content = self.area.layout();
        content.height(Length::Auto).flex(Some(1.0));
        element.add_child(&self.area);
        if let Some(button) = self.maximize_button.widget::<Button>() {
            button.on_click(method(element, |own: &Self, _| {
                if let Some(os) = own.os_window() {
                    os.toggle_maximized();
                }
            }));
        }
        let look = |own: &Self| {
            let is_full = own.os_window().is_some_and(|os| os.is_maximized());
            let name = if is_full {
                "window_restore"
            } else {
                "window_maximize"
            };
            let parts = own.maximize_button.children();
            if let Some(picture) = parts.first() {
                picture.style().set_background(icon(name));
            }
        };
        element.on(
            EventKind::Tick,
            method(element, move |own: &Self, _| look(own)),
        );
    }
}

// ---- the manager ----

/// `FloatingViewManager`.
impl Editor {
    fn floating_window(&self, view: ViewId) -> Option<UIElement> {
        let windows = self.floating.borrow().clone();
        windows.into_iter().find(|window| {
            let window = window.widget::<FloatingWindow>();
            window.is_some_and(|window| window.views().contains(&view))
        })
    }

    /// `windows` — the floating windows there are, the oldest first.
    pub fn floating_windows(&self) -> Vec<UIElement> {
        self.floating.borrow().clone()
    }

    /// `isFloating`.
    pub fn is_floating(&self, view: ViewId) -> bool {
        self.floating_window(view).is_some()
    }

    /// `bringToFront` — has its tab in front of the others, in the editor or in the window it floats in, which
    /// comes to the front as well. False when it is gone.
    pub fn bring_to_front(&self, view: ViewId) -> bool {
        let Some(element) = self.floating_window(view) else {
            return self.edit_dock(|dock| dock.select(view));
        };
        let Some(window) = element.widget::<FloatingWindow>() else {
            return false;
        };
        if let Some(os) = window.os_window() {
            os.focus();
        }
        let area = window.dock_area();
        area.is_some_and(|area| area.edit(|dock| dock.select(view)))
    }

    /// `floatView` — tears a view off into a window of its own: where that was the last time, or else over
    /// the pane it is in. False, with nothing moved, when it must not float, is not docked, or there is
    /// nowhere to put it.
    pub fn float(&self, view: ViewId) -> bool {
        let seen = self.views.get(view).filter(|view| view.can_float);
        let pane = self.dock().pane_of(view).map(Pane::id);
        let (Some(seen), Some(area), Some(pane)) = (seen, self.dock_area(), pane) else {
            return false;
        };
        let over = area
            .pane(pane)
            .filter(|pane| pane.size().cmpgt(Vec2::ZERO).all());
        // From where it is laid out to where it is seen.
        let over = over.map(|pane| {
            let seen = pane.local_to_world();
            let corner = |at: Vec2| seen.transform_point3(at.extend(0.0)).truncate();
            let (min, max) = (pane.position(), pane.position() + pane.size());
            Area {
                min: corner(min),
                max: corner(max),
            }
        });
        let placement = self.placements.borrow().get(&seen.name).copied();
        let Some(window) = self.open_floating(seen.title(), placement, over) else {
            return false;
        };
        self.edit_dock(|dock| dock.remove(view));
        if let Some(area) = window
            .widget::<FloatingWindow>()
            .and_then(FloatingWindow::dock_area)
        {
            area.edit(|dock| dock.insert(view, dock.at(&Place::new("")), None));
        }
        true
    }

    fn open_floating(
        &self,
        title: Text,
        placement: Option<Placement>,
        over: Option<Area>,
    ) -> Option<UIElement> {
        let own = self.own.get()?;
        let element = self
            .kit
            .element(FloatingWindow::new(&self.kit, &self.views, title.clone()));
        let window = element.widget::<FloatingWindow>()?;
        // Stylesheets say `.__editor__ code-editor`, and it is not in the editor any more.
        let is_state = |class: &String| {
            ["__hovered__", "__focused__", "__disabled__", "__root__"].contains(&class.as_str())
        };
        for class in own.classes().iter().filter(|class| !is_state(class)) {
            element.add_class(class);
        }
        let closed = element.downgrade();
        let close = with_editor(&own, move |editor| {
            if let Some(window) = closed.upgrade() {
                editor.close_floating(&window);
            }
        });
        let close: Rc<dyn Fn()> = Rc::new(close);
        if let Some(button) = window.close_button.widget::<Button>() {
            let close = Rc::clone(&close);
            button.on_click(move |_| close());
        }
        if let Some(area) = window.dock_area() {
            self.add_to_tab_menu(&own, area);
            let (emptied, close) = (element.downgrade(), Rc::clone(&close));
            area.on_change(move || {
                let window = emptied.upgrade();
                let window = window
                    .as_ref()
                    .and_then(UIElement::widget::<FloatingWindow>);
                if window.is_some_and(|window| window.views().is_empty()) {
                    close();
                }
            });
        }
        // Two edits with a press in between are two, here as well.
        let history = self.history.downgrade();
        element.on_capture(EventKind::MouseDown, move |_| {
            super::shell::end_gesture(&history);
        });

        let os = self.host.open_window(WindowRequest {
            root: element.clone(),
            drag_area: Some(window.title_bar.clone()),
            title,
            placement,
            over,
            on_close: close,
        });
        if let Some(os) = os {
            window.os.replace(Some(os));
            set_displayed(&window.maximize_button, true);
            let scaled = element.downgrade();
            let bar = with_editor(&own, move |editor| {
                let window = scaled.upgrade();
                let window = window
                    .as_ref()
                    .and_then(UIElement::widget::<FloatingWindow>);
                let mut menu = MenuBuilder::default();
                if let Some(window) = window {
                    editor.append_scale_menu(&mut menu, window);
                    let ui = window.own.get().and_then(|own| own.ui());
                    if let Some(ui) = ui {
                        editor.open_menu_in(&ui, menu, ui.pointer());
                    }
                }
            });
            window.title_bar.on(EventKind::MouseDown, move |event| {
                if event.button == 1 {
                    bar();
                }
            });
        } else {
            let ui = own.ui()?;
            let nudge = Vec2::splat(CASCADE) * (self.floating.borrow().len() + 1) as f32;
            let known = placement.filter(|known| known.size().cmpgt(IVec2::ZERO).all());
            let (at, size) = match (known, over) {
                (Some(known), _) => (known.position().as_vec2(), known.size().as_vec2()),
                (None, Some(over)) => (over.min + nudge, over.size()),
                (None, None) => (nudge, PANEL_SIZE),
            };
            let screen = Vec2::new(ui.screen().width as f32, ui.screen().height as f32);
            let at = ui.root().to_local(at) - ui.root().position();
            window.become_panel(&element, at, size, screen);
            if !ui.root().add_child(&element) {
                return None;
            }
        }
        self.floating.borrow_mut().push(element.clone());
        Some(element)
    }

    /// What the menu of a tab says about floating.
    pub(super) fn add_to_tab_menu(&self, own: &UIElement, area: &DockArea) {
        let own = own.downgrade();
        area.on_menu(move |view, menu| {
            let own = own.upgrade();
            let Some(editor) = own.as_ref().and_then(UIElement::widget::<Self>) else {
                return;
            };
            let Some(own) = &own else {
                return;
            };
            if let Some(window) = editor.floating_window(view) {
                let back = with_editor(own, move |editor| {
                    editor.dock_back(view);
                });
                menu.leaf((icon("window_restore"), "editor.tab.dock_back"), back);
                if let Some(window) = window.widget::<FloatingWindow>() {
                    editor.append_scale_menu(menu, window);
                }
            } else if editor.views.get(view).is_some_and(|view| view.can_float) {
                let float = with_editor(own, move |editor| {
                    editor.float(view);
                });
                menu.leaf((icon("window_maximize"), "editor.tab.float"), float);
            }
        });
    }

    /// `appendScaleMenu`. Nothing for a panel, which has the scale of the UI it is in.
    fn append_scale_menu(&self, menu: &mut MenuBuilder, window: &FloatingWindow) {
        let (Some(os), Some(own)) = (window.os_window(), self.own.get()) else {
            return;
        };
        let (current, views) = (os.placement().scale, window.views());
        let own = own.downgrade();
        menu.branch("editor.window.scale", |menu| {
            let most = os.max_scale();
            scale_entries(menu, current, (FOLLOW_GAME, most), move |scale| {
                os.set_scale(scale);
                let own = own.upgrade();
                if let Some(editor) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    editor.remember(&views, os.placement());
                }
            });
        });
    }

    /// `rememberPlacement`.
    fn remember(&self, views: &[ViewId], placement: Placement) {
        let mut placements = self.placements.borrow_mut();
        for name in views.iter().filter_map(|view| self.views.name(*view)) {
            placements.insert(name, placement);
        }
    }

    /// `dockBack` — puts a view back where it belongs in the editor. False when it does not float.
    pub fn dock_back(&self, view: ViewId) -> bool {
        let Some(element) = self.floating_window(view) else {
            return false;
        };
        let Some(window) = element.widget::<FloatingWindow>() else {
            return false;
        };
        // Before it leaves. The window may stay, for there may be others in it.
        self.remember(&window.views(), window.placement());
        if let Some(area) = window.dock_area() {
            area.edit(|dock| dock.remove(view));
        }
        self.place(view);
        true
    }

    /// `closeWindow` — puts what is in a floating window back into the editor. False when it is closed.
    pub fn close_floating(&self, element: &UIElement) -> bool {
        let place = self
            .floating
            .borrow()
            .iter()
            .position(|other| other == element);
        let Some((place, window)) = place.zip(element.widget::<FloatingWindow>()) else {
            return false;
        };
        self.floating.borrow_mut().remove(place);
        let views = window.views();
        self.remember(&views, window.placement());
        if let Some(area) = window.dock_area() {
            area.edit(|dock| {
                for view in &views {
                    dock.remove(*view);
                }
            });
        }
        for view in views {
            self.place(view);
        }
        match window.os.take() {
            Some(os) => os.close(),
            None => {
                element.remove_self();
            }
        }
        true
    }

    /// `closeAll`.
    pub fn close_all_floating(&self) {
        for window in self.floating_windows() {
            self.close_floating(&window);
        }
    }

    /// `capture` and `captureBounds` — the windows that are open. Where they are is remembered as well.
    pub(super) fn capture_floating(&self) -> Vec<FloatingLayout> {
        let windows = self.floating_windows().into_iter();
        let layouts = windows.filter_map(|element| {
            let window = element.widget::<FloatingWindow>()?;
            let placement = window.placement();
            self.remember(&window.views(), placement);
            let dock = window.dock_area()?.dock();
            Some(FloatingLayout {
                placement,
                layout: dock.layout(|view| self.views.name(view)),
            })
        });
        layouts.collect()
    }

    /// `restore` — opens the windows again, with those of their views that are docked and may float. One
    /// that nothing is left of is not opened.
    pub(super) fn restore_floating(&self, layouts: &[FloatingLayout]) {
        for layout in layouts {
            let dock = self.dock();
            let mut docked: Vec<_> = dock.views();
            docked.retain(|view| self.views.get(*view).is_some_and(|view| view.can_float));
            let mut found = Vec::new();
            for name in layout.layout.view_names() {
                let is_it = |view: &ViewId| self.views.name(*view).as_deref() == Some(name);
                if let Some(place) = docked.iter().position(is_it) {
                    found.push((name.to_owned(), docked.remove(place)));
                }
            }
            let Some(first) = found.first().and_then(|(_, view)| self.views.get(*view)) else {
                continue;
            };
            let window = self.open_floating(first.title(), Some(layout.placement), None);
            let Some(window) = window else {
                continue;
            };
            self.edit_dock(|dock| {
                for (_, view) in &found {
                    dock.remove(*view);
                }
            });
            if let Some(area) = window
                .widget::<FloatingWindow>()
                .and_then(FloatingWindow::dock_area)
            {
                area.edit(|dock| {
                    dock.load(&layout.layout, |name| take_named(&mut found, name));
                    dock.trim();
                });
            }
            // Those a file has in a window that is split, which no pane is for.
            for (_, view) in found {
                self.place(view);
            }
        }
    }

    /// The pane a floating view is in, for the tests of the shell.
    #[cfg(test)]
    pub(super) fn floating_pane(&self, view: ViewId) -> Option<super::dock::NodeId> {
        let window = self.floating_window(view)?;
        let dock = window.widget::<FloatingWindow>()?.dock_area()?.dock();
        dock.pane_of(view).map(Pane::id)
    }
}

/// Takes the first of that name.
pub(super) fn take_named(from: &mut Vec<(String, ViewId)>, name: &str) -> Option<ViewId> {
    let place = from.iter().position(|(other, _)| other == name)?;
    Some(from.remove(place).1)
}

#[cfg(test)]
mod tests {
    use super::super::View;
    use super::super::area::tests::entries;
    use super::super::dock::{CENTER, Edge, LEFT, RIGHT};
    use super::super::shell::tests::Fixture;
    use super::*;
    use crate::gui::ui::elements::fixture::{drag, of};

    fn window(element: &UIElement) -> &FloatingWindow {
        of(element)
    }

    #[test]
    fn a_view_floats_in_a_panel_and_docks_back() {
        let test = Fixture::new();
        let (editor, ui) = (test.editor(), &test.ui);
        let view = test.add("notes", CENTER);
        let tab_menu = |view| {
            let window = editor.floating_window(view);
            let area = window.map_or(editor.area.clone(), |w| window_area(&w));
            entries(of::<DockArea>(&area).tab_menu(view))
        };
        assert!(tab_menu(view).contains(&"editor.tab.float".to_owned()));
        let pane = editor.dock().pane_of(view).unwrap().id();
        let over = editor.dock_area().unwrap().pane(pane).unwrap().rect();
        assert!(editor.float(view) && !editor.float(view));
        ui.settle();
        let element = editor.floating_windows().remove(0);
        assert!(editor.is_floating(view) && editor.dock().pane_of(view).is_none());
        let rect = element.rect();
        assert_eq!((rect.left - over.left, rect.width()), (28, over.width()));
        assert!(element.has_class("__editor__") && !element.has_class("__focused__"));
        assert!(test.element(view).ui().is_some() && test.element(view).size().x > 50.0);
        assert!(tab_menu(view).contains(&"editor.tab.dock_back".to_owned()));
        assert!(!window(&element).maximize_button.is_displayed());

        // Dragged off the screen, all of it stays there.
        let bar = window(&element).title_bar.position() + Vec2::new(8.0, 6.0);
        drag(ui, bar.into(), (-900.0, 5000.0));
        let rect = element.rect();
        assert_eq!((rect.left, rect.down), (0, 300));
        let at = window(&element).title_bar.position() + Vec2::new(8.0, 6.0);
        drag(ui, at.into(), (5000.0, -900.0));
        assert_eq!((element.rect().right, element.rect().up), (400, 0));

        let placement = window(&element).placement();
        assert!(editor.dock_back(view) && !editor.dock_back(view));
        assert_eq!(
            editor.dock().at(&Place::new(CENTER)),
            editor.dock().pane_of(view).unwrap().id()
        );
        assert!(editor.floating_windows().is_empty() && element.parent().is_none());
        // And the next time it is where it was.
        assert!(editor.float(view));
        ui.settle();
        let element = editor.floating_windows().remove(0);
        assert_eq!(window(&element).placement(), placement);
    }

    fn window_area(element: &UIElement) -> UIElement {
        window(element).area.clone()
    }

    #[test]
    fn a_panel_is_as_good_a_dock_as_the_editor() {
        let test = Fixture::new();
        let editor = test.editor();
        let [a, b, c] = ["a", "b", "c"].map(|name| test.add(name, CENTER));
        test.ui.settle();
        assert!(editor.float(a));
        let element = editor.floating_windows().remove(0);
        let area = window(&element).dock_area().unwrap();
        // Another tab is dragged onto it.
        test.ui.settle();
        let tab = editor.dock_area().unwrap().tab(b).unwrap();
        // Not by its cross.
        let from = tab.position() + 5.0;
        let to = window(&element).area.position() + window(&element).area.size() / 2.0;
        drag(&test.ui, from.into(), to.into());
        assert_eq!(area.dock().views(), [a, b]);
        assert_eq!(editor.dock().pane_of(b), None);
        area.edit(|dock| dock.split(b, dock.panes()[0].id(), Edge::Bottom));
        let shape = area.dock().layout(|view| editor.views.name(view));

        // Closed and opened again it is the same.
        let layouts = editor.capture_floating();
        editor.close_all_floating();
        assert!(
            [a, b, c]
                .iter()
                .all(|view| editor.dock().pane_of(*view).is_some())
        );
        editor.restore_floating(&layouts);
        assert_eq!(editor.capture_floating(), layouts);
        assert_eq!(layouts[0].layout, shape);
        assert_ne!(editor.floating_pane(a), editor.floating_pane(b));

        // With its last view a window goes.
        let element = editor.floating_windows().remove(0);
        let area = window(&element).dock_area().unwrap();
        editor.dock_back(a);
        assert_eq!(editor.floating_windows().len(), 1);
        area.edit(|dock| dock.remove(b));
        assert!(editor.floating_windows().is_empty() && element.parent().is_none());

        // One that nothing is left of is not opened.
        editor.views.remove(b);
        editor.remove_view(a);
        editor.restore_floating(&layouts);
        assert!(editor.floating_windows().is_empty());
    }

    #[test]
    fn a_view_that_must_not_float_does_not() {
        let test = Fixture::new();
        let editor = test.editor();
        let element = test.bench.kit.element("scene", "");
        let fixed = editor.add_view(
            View {
                can_float: false,
                ..View::new("scene", Texture::default(), &element)
            },
            Place::new(LEFT),
        );
        assert!(!editor.float(fixed) && !editor.float(ViewId(99)));
        assert!(editor.floating_windows().is_empty());
        let layouts = [FloatingLayout {
            layout: LayoutNode {
                views: vec!["scene".to_owned(), "nobody".to_owned()],
                ..LayoutNode::default()
            },
            ..FloatingLayout::default()
        }];
        editor.restore_floating(&layouts);
        assert!(editor.floating_windows().is_empty());

        // Nor by dragging it onto a panel.
        let other = test.add("other", CENTER);
        test.ui.settle();
        assert!(editor.float(other));
        test.ui.settle();
        let panel = editor.floating_windows().remove(0);
        let tab = editor.dock_area().unwrap().tab(fixed).unwrap();
        let from = tab.position() + 5.0;
        let to = window(&panel).area.position() + window(&panel).area.size() / 2.0;
        drag(&test.ui, from.into(), to.into());
        assert_eq!(window(&panel).views(), [other]);
        assert!(editor.dock().pane_of(fixed).is_some());
        editor.close_all_floating();

        // A file somebody broke, with views where there is no pane, loses none.
        let layouts = [FloatingLayout {
            layout: LayoutNode {
                views: vec!["other".to_owned()],
                ..LayoutNode::editor()
            },
            ..FloatingLayout::default()
        }];
        editor.restore_floating(&layouts);
        assert!(editor.floating_windows().is_empty());
        assert!(editor.dock().pane_of(other).is_some());

        // Outside of a UI there is nowhere to put it, and nothing is moved.
        let view = test.add("a", RIGHT);
        test.element.remove_self();
        assert!(!editor.float(view));
        assert!(editor.dock().pane_of(view).is_some());
    }

    #[test]
    fn a_window_of_the_system_is_preferred() {
        let test = Fixture::with_windows();
        let editor = test.editor();
        let view = test.add("notes", CENTER);
        test.ui.settle();
        assert!(editor.float(view));
        let element = editor.floating_windows().remove(0);
        let os = test.desktop.windows.borrow()[0].clone();
        let ui = os.ui.borrow().clone().unwrap();
        assert!(element.ui().as_ref() == Some(&ui));
        assert!(os.over.is_some_and(|over| over.size().x > 50.0));
        ui.settle();
        assert!(test.element(view).size().x > 300.0);
        window(&element).maximize_button.widget::<Button>().unwrap();
        super::super::area::tests::press(&ui, ".__floating-window_title-bar__ > button");
        assert!(os.is_maximized.get());

        let mut menu = MenuBuilder::default();
        editor.append_scale_menu(&mut menu, window(&element));
        let names = entries(menu);
        let expected = [
            "editor.window.scale",
            "editor.window.scale.follow_game",
            "options.guiScale.auto",
            "1",
            "2",
            "3",
            "4",
        ];
        assert_eq!(names, expected);

        // Its own cross docks what is in it.
        (os.on_close)();
        assert!(os.ui.borrow().is_none() && editor.dock().pane_of(view).is_some());
        let known = editor.placements.borrow()["notes"];
        assert_eq!(known, os.placement.get());
        assert!(editor.float(view));
        let again = test.desktop.windows.borrow()[1].clone();
        assert_eq!(again.placement.get(), known, "it opens where it was");
        // The editor going takes them along.
        test.element.remove_self();
        assert!(again.ui.borrow().is_none() && editor.floating_windows().is_empty());
    }
}
