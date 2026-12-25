//! `editor.ui` — the editor itself: its window, where the views in it are, and those every editor has.
//!
//! # One value, and who follows it
//!
//! `Editor` and `SplittableWindow` are 97 KB of Java, and between them one state machine: which view is in
//! which pane, on top of which other, and what happens to the rest when one is moved. Java keeps that state
//! in the elements that show it, so every operation is surgery on a live tree, and reading a layout, saving
//! one, floating a view and maximizing a pane are four more programs that walk it.
//!
//! Here the state is a value, a [`Dock`](dock::Dock), and three things follow from that:
//!
//! - **An operation is arithmetic on a tree.** It is written, and tested, without a UI.
//! - **There is one way from it to the elements.** [`DockArea`](area::DockArea) compares what there is with
//!   what there should be. Moving a view, undoing a maximize and loading a file are all "the value is
//!   another now".
//! - **A layout in a file is the value with names in it**, and a floating window has a value of its own.
//!
//! The elements keep what they are better at. [`SplitView`](crate::gui::ui::elements::container::SplitView)
//! is dragged by its edge and [`TabView`](crate::gui::ui::elements::container::TabView) picks a tab, and the
//! area reads both back.
//!
//! What is left of `Editor` is what an editor does and not where things are: the project that is open and
//! what is asked before it is closed, the actions, and the bar at the top. That is [`shell`].
//!
//! # How it is split
//!
//! By what holds without the rest, and not one file for each class:
//!
//! | File | Java |
//! |---|---|
//! | [`dock`] | `SplittableWindow`, `EditorLayout`, and what `ViewContainer` knows. No elements |
//! | [`area`] | what `SplittableWindow`, `ViewContainer` and `View` show, and dragging tabs |
//! | [`shell`] | `Editor` |
//! | [`window`] | `EditorWindow`, `EditorOsWindow`, and what is asked of a host |
//! | [`floating`] | `floating/` |
//! | [`store`] | `EditorLayoutStore`, `EditorProjectStore`, `ResourceTabLayoutStore` |
//! | [`menu`] | `menu/` |
//! | [`history_view`] | `HistoryView` |
//! | [`resource_view`] | `ResourceView`, `ResourceTabLayout` |
//! | [`resource_host`] | what `Editor` is to the resources, and `OPENED_VIEWS` |
//! | [`scene`] | `sceneeditor/` |
//!
//! `editor.ui.browser` and `editor.ui.resource` are [`editor::browser`](crate::editor::browser) and
//! [`editor::resource`](crate::editor::resource). The shell knows the first as a
//! [`Browser`](resource_view::Browser) and the second as the element in a
//! [`ResourceTab`](resource_view::ResourceTab), and both know the shell as a
//! [`ResourceHost`](crate::editor::resource::ResourceHost). [`resource_host`] is where the two meet.
//!
//! # Without a window
//!
//! Nothing here owns a framebuffer. [`Editor`](shell::Editor) and [`EditorWindow`](window::EditorWindow) are
//! elements in whatever UI they are put, and so they work in a test, on the game's screen and in a window of
//! the system. What only the last two have is asked of an [`EditorHost`](window::EditorHost), whose header
//! says what `mod-ldlib2` has to bring. With `()` there are no other windows, and a view that floats is in a
//! panel over the editor.
//!
//! # What was dropped
//!
//! - `EditorHost.getHostedEditor` and `View.getEditor`: a view that needs the editor has it from where it is
//!   made.
//! - `InspectorView`. It is an [`Inspector`](crate::gui::ui::elements::inspector::Inspector) that tells the
//!   history, which is three lines of [`shell`].
//! - `Editor.emptyEditor`. It was there for widgets that needed one to exist, and none here does.

pub mod area;
pub mod dock;
pub mod floating;
pub mod history_view;
pub mod menu;
pub mod resource_host;
pub mod resource_view;
pub mod scene;
pub mod shell;
pub mod store;
pub mod window;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::gui::ui::elements::text::Text;
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::widget::UIElement;

/// Which [`View`] of an editor it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ViewId(u64);

/// `onClose`, of a view that keeps to itself what is done in it until it is saved. It is asked when the view is
/// closed, and as in Java not when the editor around it is.
#[derive(Clone)]
pub struct Unsaved {
    /// Whether closing it would lose something.
    pub is_dirty: Rc<dyn Fn() -> bool>,
    /// Saves it. False when it could not be, and then the view stays. That it could not is its own to say.
    pub save: Rc<dyn Fn() -> bool>,
}

/// `View` — something with a tab. In Java it is an element to be extended. Here it has one.
#[derive(Clone)]
pub struct View {
    /// `name` — a translation key, and what a saved layout calls it.
    pub name: String,
    /// `icon`.
    pub icon: Texture,
    /// What it shows.
    pub element: UIElement,
    /// `dynamicName` — what its tab says, asked in every tick. At first the name.
    pub title: Option<Rc<dyn Fn() -> Text>>,
    /// `canRemove` — whether its tab has a cross.
    pub can_close: bool,
    /// `floatable` — whether it can be in a window of its own.
    pub can_float: bool,
    /// `onRemove` — called when the user closes it.
    pub on_close: Option<Rc<dyn Fn()>>,
    /// Asks whether to save it before it is closed, and closes it without a question when there is nothing to
    /// save.
    pub unsaved: Option<Unsaved>,
}

impl View {
    /// `new View(name, icon)`. The element has all of the pane.
    pub fn new(name: &str, icon: Texture, element: &UIElement) -> Self {
        let full = Length::Percent(100.0);
        element.layout().width(full).height(full);
        Self {
            name: name.to_owned(),
            icon,
            element: element.clone(),
            title: None,
            can_close: false,
            can_float: true,
            on_close: None,
            unsaved: None,
        }
    }

    /// Whether closing it would lose something.
    pub fn is_dirty(&self) -> bool {
        self.unsaved.as_ref().is_some_and(|own| (own.is_dirty)())
    }

    /// `getViewName`.
    pub fn title(&self) -> Text {
        let title = self.title.as_ref().map(|title| title());
        title.unwrap_or_else(|| self.name.as_str().into())
    }
}

/// The views of one editor, wherever they are.
#[derive(Default)]
pub struct Views {
    all: RefCell<Vec<(ViewId, View)>>,
    next: Cell<u64>,
}

impl Views {
    /// Another one. It is not shown anywhere yet.
    pub fn add(&self, view: View) -> ViewId {
        let id = ViewId(self.next.get());
        self.next.set(id.0 + 1);
        self.all.borrow_mut().push((id, view));
        id
    }

    /// A copy of it.
    pub fn get(&self, id: ViewId) -> Option<View> {
        let all = self.all.borrow();
        let view = all.iter().find(|(other, _)| *other == id);
        view.map(|(_, view)| view.clone())
    }

    /// `getName`.
    pub fn name(&self, id: ViewId) -> Option<String> {
        self.get(id).map(|view| view.name)
    }

    /// Forgets one.
    pub fn remove(&self, id: ViewId) -> Option<View> {
        let mut all = self.all.borrow_mut();
        let place = all.iter().position(|(other, _)| *other == id)?;
        Some(all.remove(place).1)
    }

    /// All of them, in the order they came.
    pub fn ids(&self) -> Vec<ViewId> {
        self.all.borrow().iter().map(|(id, _)| *id).collect()
    }
}
