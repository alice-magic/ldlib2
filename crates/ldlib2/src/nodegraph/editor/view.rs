//! `GraphEditorView` — a graph that is open, the graphs in it one went into, and which of them are saved.
//!
//! # Files and levels
//!
//! Java has a stack of levels, each with a canvas. A level that came from another file has that graph, the path
//! and what was last saved, and all others go by the graph the view was opened with. So in a graph of its own
//! *inside* of a graph from another file, saving writes the first one, and the edit is gone.
//!
//! There are two things here. A `Document` is a graph with a file: what is in it, what is in the file, and where
//! that is, a [`GraphOrigin`]. A `Level` is a canvas on a document, and the way into it: none for the graph itself,
//! and else the subgraphs to go through. That is all a canvas needs to [borrow](super::super::gui::element) the
//! graph it shows. What a level is saved to is its document's file, however far in it is.
//!
//! # What is not saved
//!
//! A document differs from its file when it would be written otherwise. That is asked of the graph itself, now and
//! then for the mark on the tab, and once more when it matters. No flag says so, for undo and other people's
//! edits would have to keep it right.
//!
//! One that was left with something unsaved in it stays open behind the others. [`save`](GraphEditorView::save)
//! saves all there are, and going into it again shows it as it was left.
//!
//! # Others
//!
//! When a graph is saved, wherever that is, the [`SubgraphRegistry`] says so. The nodes in here that show it
//! follow, and if it is one that is open here and has no edits, it is read again.
//!
//! # Deviations
//!
//! - **Leaving a graph loses nothing.** Java throws the level away, with what was not saved in it, and leaves the
//!   mark on the tab. Saving then writes the first graph, which has not changed.
//! - A graph that could not be saved is still unsaved, and the user is told. In Java it counts as saved.
//! - A subgraph from a file that is not ours to write is only shown. In Java it can be edited, and saving does
//!   nothing.
//! - What follows when another graph is saved is no edit. In Java the graph is unsaved from then on, though
//!   nobody touched it, and is not read again when it is saved elsewhere.
//! - A graph that is read again is left only as far as it has other subgraphs now, and what one looks at stays.
//!   Java goes back to the first graph.
//! - A colour is picked in a dialog, and is one step of undo. In Java it is a step for every place the pointer
//!   goes over.
//! - What is changed about how a canvas is set up is so for all that are open of that kind of graph. In Java the
//!   others find out when they load a graph.
//! - A view that is taken out of its UI, to be put elsewhere, still hears of what is saved.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glam::Vec2;
use serde::Deserialize;
use serde_json::Value;
use taffy::{AlignItems, FlexDirection};
use uuid::Uuid;

use super::registry::SubgraphRegistry;
use super::resource::DraggingGraph;
use crate::gui::ui::elements::color::ColorSelector;
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::dialog::Dialog;
use crate::gui::ui::elements::menu::Menu;
use crate::gui::ui::elements::skin::{RECT_SOLID, texture};
use crate::gui::ui::elements::text::Text;
use crate::gui::ui::elements::{Bindable, Own, Toolkit, method, set_displayed};
use crate::gui::ui::style::values::Length;
use crate::gui::ui::widget::{Drag, EventKind, Plain, UIElement, UIEvent, Widget};
use crate::nodegraph::graph::GraphModel;
use crate::nodegraph::gui::inspect::color_of;
use crate::nodegraph::gui::{
    CanvasLink, Command, GraphCanvas, GraphView, PreferenceStore, Preferences, Request, breadcrumb,
    inline, library,
};
use crate::nodegraph::node::{NodeKind, SubgraphTarget};
use crate::syncdata::{PersistedSerializable, Subscription};

const FULL: Length = Length::Percent(100.0);
/// How many ticks go by between two looks at whether anything changed.
const TICKS: u64 = 20;
/// How long it is said what a paste left out, in seconds.
const NOTICE: f32 = 5.0;
const ROOT: &str = "graph.breadcrumb.root";
const SUBGRAPH: &str = "graph.breadcrumb.subgraph";

/// Where a graph that is edited is from and goes to: `rootPath` and `onSaved` of the view, and `externalPath` and
/// `saveHandler` of a level.
pub trait GraphOrigin {
    /// By which other graphs refer to it, now, for a file can be renamed. `None` for one that none can.
    fn path(&self) -> Option<String> {
        None
    }

    /// `canEdit` — whether it can be saved. If not, it is only shown: `setReadOnly`.
    fn is_writable(&self) -> bool {
        true
    }

    /// Reads it. `None` when there is none, or it is broken.
    fn load(&self) -> Option<GraphModel>;

    /// `serializeGraph` — what [`save`](Self::save) would write. When that is another than it was, there is
    /// something to save. One that writes more than the graph has that in here as well.
    fn value(&self, graph: &GraphModel) -> Value {
        graph.to_value()
    }

    /// `onSaved.accept(tag)` — writes it. False when that failed, and then it is as unsaved as it was. Who has to
    /// know is told by the view.
    fn save(&self, graph: &GraphModel) -> bool;
}

/// Finds a graph by the path another one has for it, to be edited.
pub type FindGraph = Rc<dyn Fn(&str) -> Option<Rc<dyn GraphOrigin>>>;
/// `graphViewFactory` — puts a [`GraphCanvas`] into what is to be around it, and returns that.
pub type FrameMaker = Rc<dyn Fn(&UIElement) -> UIElement>;

/// What a [`GraphEditorView`] is made with.
#[derive(Clone)]
pub struct GraphTools {
    /// To make elements with.
    pub kit: Toolkit,
    /// The same that all editors have.
    pub registry: SubgraphRegistry,
    /// How a canvas for each kind of graph is set up. What the user changes about it is written there.
    pub preferences: Rc<RefCell<PreferenceStore>>,
    /// The way into a subgraph that is in another file.
    pub find: FindGraph,
    /// What is around every canvas.
    pub frame: FrameMaker,
}

impl GraphTools {
    /// For graphs that show none from another file, with nothing around the canvas.
    pub fn new(kit: &Toolkit, preferences: PreferenceStore) -> Self {
        Self {
            kit: kit.clone(),
            registry: SubgraphRegistry::default(),
            preferences: Rc::new(RefCell::new(preferences)),
            find: Rc::new(|_| None),
            frame: Rc::new(UIElement::clone),
        }
    }
}

/// A graph with a file of its own. See [the module](self).
struct Document {
    origin: Rc<dyn GraphOrigin>,
    graph: RefCell<GraphModel>,
    /// `savedTag` and `levelSavedTag`.
    saved: RefCell<Value>,
}

impl Document {
    fn open(origin: Rc<dyn GraphOrigin>) -> Option<Rc<Self>> {
        let graph = origin.load()?;
        Some(Rc::new(Self {
            saved: RefCell::new(origin.value(&graph)),
            origin,
            graph: RefCell::new(graph),
        }))
    }

    /// Whether it would be written otherwise than it is in its file.
    fn is_dirty(&self) -> bool {
        // Somebody who is asked in the middle of an edit has something to lose.
        let graph = self.graph.try_borrow();
        graph.map_or(true, |graph| {
            self.origin.value(&graph) != *self.saved.borrow()
        })
    }

    /// Lends the graph at the end of `way`, if there is one and nobody else has it.
    fn lend(&self, way: &[Uuid], run: &mut dyn FnMut(&mut GraphModel)) {
        fn descend(graph: &mut GraphModel, way: &[Uuid], run: &mut dyn FnMut(&mut GraphModel)) {
            match way {
                [] => run(graph),
                [next, rest @ ..] => {
                    graph.edit_local_subgraph(*next, |inner| descend(inner, rest, run));
                }
            }
        }
        if let Ok(mut graph) = self.graph.try_borrow_mut() {
            descend(&mut graph, way, run);
        }
    }

    /// `redefineSubgraphNodeModelsByPath`, which is no edit.
    fn follow(&self, path: &str) {
        let was_dirty = self.is_dirty();
        let Ok(mut graph) = self.graph.try_borrow_mut() else {
            return;
        };
        graph.redefine_subgraph_nodes_at(path);
        if !was_dirty {
            self.saved.replace(self.origin.value(&graph));
            graph.mark_saved();
        }
    }
}

/// `Level` — a canvas, and which graph is on it.
#[derive(Clone)]
struct Level {
    /// A translation key, or the title of a node.
    label: String,
    document: Rc<Document>,
    /// The subgraphs to go through from the graph of the document.
    way: Vec<Uuid>,
    /// Whether it, or one it was reached through, is only shown.
    is_read_only: bool,
    canvas: UIElement,
    /// What is around the canvas.
    frame: UIElement,
    /// How the canvas was set up at the last look.
    preferences: Rc<Cell<Preferences>>,
}

impl Level {
    fn with<R>(&self, run: impl FnOnce(&mut GraphView, &mut GraphModel) -> R) -> Option<R> {
        self.canvas.widget::<GraphCanvas>()?.with(run)
    }
}

/// `GraphEditorView`. A widget.
pub struct GraphEditorView {
    tools: GraphTools,
    own: Own,
    /// `header` of the canvas, which in Java the save button and the breadcrumb move to.
    pub header: UIElement,
    /// `saveButton`. It is not there while the graph is only shown: an inactive one says that there is nothing
    /// to save yet, which is something else.
    pub save_button: UIElement,
    crumbs: UIElement,
    body: UIElement,
    /// `levelStack`, the first graph first.
    levels: RefCell<Vec<Level>>,
    /// Every file that is open, the first graph first.
    documents: RefCell<Vec<Rc<Document>>>,
    /// `isDirty`, as of the last look.
    shows_dirty: Cell<bool>,
    /// `isSavingSelf`.
    is_saving: Cell<bool>,
    listening: RefCell<Subscription>,
}

impl GraphEditorView {
    /// `new GraphEditorView(graphViewFactory)`, of nothing.
    pub fn new(tools: &GraphTools) -> Self {
        let kit = &tools.kit;
        let row = |class: &str| {
            let part = kit.part(class);
            let layout = part.layout();
            layout.flex_direction(FlexDirection::Row).height(FULL);
            layout.align_items(Some(AlignItems::Center));
            part
        };
        let header = row("__graph-editor-view_header__");
        header.layout().width(FULL).height(16.0).padding_all(1.0);
        header.style().set_background(texture(RECT_SOLID));
        header.style().set_overflow_visible(false);
        let save_button = kit.element(Button::new(kit));
        save_button.add_class("__graph-editor-view_save__");
        save_button.layout().height(FULL);
        if let Some(button) = save_button.widget::<Button>() {
            button.set_text("ldlib.gui.editor.menu.save");
        }
        let crumbs = row("__graph-editor-view_header-center__");
        header.add_child(&save_button);
        header.add_child(&crumbs);
        let body = kit.element(Plain);
        body.layout().width(FULL).flex(Some(1.0));
        Self {
            tools: tools.clone(),
            own: Own::default(),
            header,
            save_button,
            crumbs,
            body,
            levels: RefCell::default(),
            documents: RefCell::default(),
            shows_dirty: Cell::new(false),
            is_saving: Cell::new(false),
            listening: RefCell::new(Subscription::noop()),
        }
    }

    // ---- which graph ----

    /// `loadGraph` — opens a graph in place of the one there was. False when there is none, and then nothing has
    /// changed.
    pub fn load(&self, origin: Rc<dyn GraphOrigin>) -> bool {
        let Some(document) = Document::open(origin) else {
            return false;
        };
        let Some(level) = self.level(&document, Vec::new(), ROOT.to_owned(), false) else {
            return false;
        };
        self.documents.replace(vec![document]);
        self.levels.replace(vec![level]);
        self.show_top();
        true
    }

    /// `clear`.
    pub fn clear(&self) {
        self.levels.take();
        self.documents.take();
        self.show_top();
    }

    fn top(&self) -> Option<Level> {
        self.levels.borrow().last().cloned()
    }

    /// `getCurrentView` — the [`GraphCanvas`] that is shown. `None` when nothing is open.
    pub fn canvas(&self) -> Option<UIElement> {
        self.top().map(|level| level.canvas)
    }

    /// What the breadcrumb says, the first graph first. Translation keys, or the titles of nodes.
    pub fn path(&self) -> Vec<String> {
        let levels = self.levels.borrow();
        levels.iter().map(|level| level.label.clone()).collect()
    }

    /// `isReadOnly` — whether the graph that is shown cannot be changed.
    pub fn is_read_only(&self) -> bool {
        self.top().is_some_and(|level| level.is_read_only)
    }

    /// A canvas on the graph at the end of `way`. `None` when that leads nowhere.
    fn level(
        &self,
        document: &Rc<Document>,
        way: Vec<Uuid>,
        label: String,
        is_shown_only: bool,
    ) -> Option<Level> {
        let is_read_only = is_shown_only || !document.origin.is_writable();
        let mut view = None;
        document.lend(&way, &mut |graph| {
            let kind = graph.graph().name();
            let preferences = self.tools.preferences.borrow().get(kind);
            view = Some(GraphView::new(graph, preferences));
        });
        let mut view: GraphView = view?;
        let preferences = Rc::new(Cell::new(view.preferences));
        view.read_only = is_read_only;
        view.own_path = document.origin.path();
        let source = (Rc::clone(document), way.clone());
        let kit = &self.tools.kit;
        let canvas = GraphCanvas::new(kit, view, move |run| source.0.lend(&source.1, run));
        let canvas = kit.element(canvas.with_nodes());
        canvas.layout().width(FULL).flex(Some(1.0));
        let (own, asking) = (self.own.get()?.downgrade(), canvas.downgrade());
        canvas.widget::<GraphCanvas>()?.on_request(move |request| {
            let own = own.upgrade();
            let own = own.as_ref().and_then(UIElement::widget::<Self>);
            if let (Some(own), Some(canvas)) = (own, asking.upgrade()) {
                own.answer(&canvas, request);
            }
        });
        let frame = (self.tools.frame)(&canvas);
        frame.layout().width(FULL).flex(Some(1.0));
        Some(Level {
            label,
            document: Rc::clone(document),
            way,
            is_read_only,
            canvas,
            frame,
            preferences,
        })
    }

    fn show_top(&self) {
        self.body.clear_children();
        self.crumbs.clear_children();
        if let Some(level) = self.top() {
            self.body.add_child(&level.frame);
        }
        if let Some(own) = self.own.get() {
            let own = own.downgrade();
            let jump = move |level| {
                let own = own.upgrade();
                if let Some(own) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    own.pop_to(level);
                }
            };
            let row = breadcrumb(&self.tools.kit, &self.path(), jump);
            row.layout().flex_direction(FlexDirection::Row).height(FULL);
            self.crumbs.add_child(&row);
        }
        self.look();
    }

    /// `enterSubgraph` — shows the graph a node of the current one stands for. False, with nothing changed, when
    /// it stands for none, or that is not found.
    pub fn enter(&self, node: Uuid) -> bool {
        let Some(level) = self.top() else {
            return false;
        };
        let found = level.with(|_, graph| match &graph.node(node)?.kind {
            NodeKind::Subgraph { target, .. } => Some((target.clone(), graph.title(node))),
            _ => None,
        });
        let Some((target, title)) = found.flatten() else {
            return false;
        };
        let label = title.filter(|title| !title.is_empty());
        let label = label.unwrap_or_else(|| SUBGRAPH.to_owned());
        match target {
            SubgraphTarget::Local(uid) => {
                let way = level.way.iter().copied().chain([uid]).collect();
                self.push(&level.document, way, label, level.is_read_only)
            }
            SubgraphTarget::External(path) => {
                let origin = (self.tools.find)(&path);
                origin.is_some_and(|origin| self.enter_graph(origin, &label))
            }
        }
    }

    /// `enterExternalGraph` — shows a graph that has a file of its own, on top of the current one. False when
    /// there is none, or nothing is open that it could be on top of.
    pub fn enter_graph(&self, origin: Rc<dyn GraphOrigin>, label: &str) -> bool {
        let path = origin.path();
        let known = {
            let documents = self.documents.borrow();
            let is_it = |own: &&Rc<Document>| path.is_some() && own.origin.path() == path;
            documents.iter().find(is_it).cloned()
        };
        let Some(document) = known.or_else(|| Document::open(origin)) else {
            return false;
        };
        let is_shown_only = self.is_read_only();
        self.push(&document, Vec::new(), label.to_owned(), is_shown_only)
    }

    fn push(&self, document: &Rc<Document>, way: Vec<Uuid>, label: String, only: bool) -> bool {
        if self.levels.borrow().is_empty() {
            return false;
        }
        let Some(level) = self.level(document, way, label, only) else {
            return false;
        };
        let is_known = |own: &Rc<Document>| Rc::ptr_eq(own, document);
        if !self.documents.borrow().iter().any(is_known) {
            self.documents.borrow_mut().push(Rc::clone(document));
        }
        self.levels.borrow_mut().push(level);
        self.show_top();
        true
    }

    /// `popToLevel` — back to a graph on the way here, the first being 0. False when that is the current one, or
    /// further in.
    pub fn pop_to(&self, level: usize) -> bool {
        if level + 1 >= self.levels.borrow().len() {
            return false;
        }
        let left = self.levels.borrow_mut().split_off(level + 1);
        self.show_top();
        drop(left);
        self.close_files();
        true
    }

    /// Forgets the files that nothing shows and that have nothing unsaved in them.
    fn close_files(&self) {
        let levels = self.levels.borrow().clone();
        let is_shown =
            |own: &Rc<Document>| levels.iter().any(|level| Rc::ptr_eq(&level.document, own));
        let is_kept = |own: &Rc<Document>| is_shown(own) || own.is_dirty();
        self.documents.borrow_mut().retain(is_kept);
    }

    // ---- saving ----

    /// `isDirty` — whether anything in here is not saved, on the way here or not.
    pub fn is_dirty(&self) -> bool {
        let documents = self.documents.borrow();
        documents.iter().any(|document| document.is_dirty())
    }

    /// The same as of the last look, for whoever asks in every frame.
    pub fn shows_dirty(&self) -> bool {
        self.shows_dirty.get()
    }

    /// `screenTick` and `refreshSaveButton`.
    fn look(&self) {
        let is_dirty = self.is_dirty();
        self.shows_dirty.set(is_dirty);
        if self.save_button.is_active() != is_dirty {
            self.save_button.set_active(is_dirty);
        }
        let can_save = self
            .levels
            .borrow()
            .last()
            .is_some_and(|own| !own.is_read_only);
        // Something may still be unsaved behind one that is only shown.
        set_displayed(&self.save_button, can_save || is_dirty);
        self.keep_preferences();
    }

    /// `GraphViewPreferences.put`, for what was changed on the canvas. What was changed on another is taken over.
    fn keep_preferences(&self) {
        let Some(level) = self.top() else {
            return;
        };
        level.with(|view, graph| {
            view.own_path = level.document.origin.path();
            let kind = graph.graph().name();
            let mut store = self.tools.preferences.borrow_mut();
            if view.preferences == level.preferences.get() {
                view.preferences = store.get(kind);
            } else {
                // Until the game ends it is as the user has it all the same.
                let _ = store.put(kind, view.preferences);
            }
            level.preferences.set(view.preferences);
        });
    }

    /// `notifySaved` — writes everything that is not saved, each graph to where it is from. False when something
    /// could not be written, and is unsaved still.
    pub fn save(&self) -> bool {
        // The first graph last, for it may show the others.
        let documents = self.documents.borrow().clone();
        let mut is_saved = true;
        for document in documents.iter().rev() {
            is_saved &= !document.is_dirty() || self.write(document);
        }
        self.close_files();
        self.look();
        is_saved
    }

    fn write(&self, document: &Rc<Document>) -> bool {
        let value = {
            let Ok(graph) = document.graph.try_borrow() else {
                return false;
            };
            if !document.origin.save(&graph) {
                return false;
            }
            document.origin.value(&graph)
        };
        document.saved.replace(value);
        for level in self.levels_of(document) {
            level.with(|view, graph| view.mark_saved(graph));
        }
        if let Ok(mut graph) = document.graph.try_borrow_mut() {
            graph.mark_saved();
        }
        if let Some(path) = document.origin.path() {
            self.is_saving.set(true);
            self.tools.registry.notify_saved(&path);
            self.is_saving.set(false);
        }
        true
    }

    /// The same, for the user, who is told when it fails.
    pub fn save_or_say(&self) -> bool {
        let is_saved = self.save();
        if !is_saved {
            let title = "ldlib.gui.editor.menu.save_failed";
            let info = "ldlib.gui.file_dialog.failed";
            self.show(&Dialog::notice(&self.tools.kit, title, info));
        }
        is_saved
    }

    fn levels_of(&self, document: &Rc<Document>) -> Vec<Level> {
        let levels = self.levels.borrow();
        let of_it = levels
            .iter()
            .filter(|level| Rc::ptr_eq(&level.document, document));
        of_it.cloned().collect()
    }

    /// `onExternalGraphSaved` — the graph at `path` was saved, here or elsewhere.
    fn on_saved(&self, path: &str) {
        let documents = self.documents.borrow().clone();
        for document in &documents {
            document.follow(path);
            let is_it = document.origin.path().as_deref() == Some(path);
            // What somebody did to it here is never thrown away.
            if is_it && !self.is_saving.get() && !document.is_dirty() {
                self.read_again(document);
            }
        }
    }

    fn read_again(&self, document: &Rc<Document>) {
        let Some(fresh) = document.origin.load() else {
            return;
        };
        {
            let Ok(mut graph) = document.graph.try_borrow_mut() else {
                return;
            };
            document.saved.replace(document.origin.value(&fresh));
            *graph = fresh;
        }
        for level in self.levels_of(document) {
            level.with(|view, graph| view.reset(graph));
        }
        // It may not have all of the subgraphs any more.
        let is_there = |level: &Level| {
            let mut is_there = false;
            level.document.lend(&level.way, &mut |_| is_there = true);
            is_there
        };
        let lost = {
            let levels = self.levels.borrow();
            levels.iter().position(|level| !is_there(level))
        };
        if let Some(below) = lost.and_then(|lost| lost.checked_sub(1)) {
            self.pop_to(below);
        }
        self.look();
    }

    // ---- what the canvas asks for ----

    fn show(&self, dialog: &UIElement) {
        let ui = self.own.get().and_then(|own| own.ui());
        if let Some((ui, dialog)) = ui.zip(dialog.widget::<Dialog>()) {
            dialog.show(ui.root());
        }
    }

    fn answer(&self, canvas: &UIElement, request: &Request) {
        let kit = &self.tools.kit;
        match request {
            Request::Enter(node) => {
                self.enter(*node);
            }
            Request::Rename(element) => {
                inline::rename(kit, canvas, *element);
            }
            Request::EditValue(place) => {
                inline::edit_value(kit, canvas, place);
            }
            Request::Library { .. } | Request::BlockLibrary(_) => {
                library::open(kit, canvas, request, None);
            }
            Request::Menu(at) => self.open_menu(canvas, *at),
            Request::PickColor(element) => self.pick_color(canvas, *element),
            Request::Skipped(names) => {
                let mut distinct: Vec<&str> = Vec::new();
                for name in names {
                    if !distinct.contains(&name.as_str()) {
                        distinct.push(name);
                    }
                }
                let lang = kit.game.localization();
                let words = distinct.join(", ");
                let info = lang.format("graph.paste.skipped", &[&names.len(), &words]);
                self.show(&Dialog::passing_notice(kit, Text::literal(info), NOTICE));
            }
            // Java writes a line into its log. That nothing happened can be seen.
            Request::Refused(_) => {}
        }
    }

    /// `createMenu`, at a place in the space the canvas is laid out in.
    fn open_menu(&self, canvas: &UIElement, at: Vec2) {
        let kit = &self.tools.kit;
        let (Some(link), Some(ui)) = (CanvasLink::new(canvas), canvas.ui()) else {
            return;
        };
        let (target, game) = (link.clone(), Rc::clone(&kit.game));
        let choose = move |choice| {
            target.attempt(|view, graph| view.choose(graph, choice, &*game));
        };
        let made = link.with(|view, graph| {
            let menu = view.menu(graph, at, &*kit.game, choose);
            (menu, view.viewport.to_canvas(at))
        });
        if let Some((menu, place)) = made
            && let Some(at) = link.to_ui(place)
        {
            Menu::open(kit, &ui, &menu, at);
        }
    }

    /// `openColorPopup`.
    fn pick_color(&self, canvas: &UIElement, element: Uuid) {
        let kit = &self.tools.kit;
        let Some(link) = CanvasLink::new(canvas) else {
            return;
        };
        let color = link.with(|_, graph| color_of(graph, element)).flatten();
        let selector = kit.element(ColorSelector::new(kit));
        let dialog = kit.element(Dialog::new(kit));
        if let Some((color, _)) = color
            && let Some(own) = selector.widget::<ColorSelector>()
            && let Some(window) = dialog.widget::<Dialog>()
        {
            own.set_value(color, false);
            selector.layout().width(FULL);
            window.set_title("graph.color_picker");
            window.content.add_child(&selector);
            let picked = selector.downgrade();
            window.add_confirm(move || {
                let picked = picked.upgrade();
                let picked = picked.as_ref().and_then(UIElement::widget::<ColorSelector>);
                if let Some(color) = picked.map(Bindable::value).filter(|now| *now != color) {
                    let color = Some(color);
                    link.dispatch(Command::SetColor { element, color });
                }
            });
            window.add_cancel();
            self.show(&dialog);
        }
    }

    // ---- events ----

    /// `onValidateCommand` and `onExecuteCommand`. The canvas takes its own while it has the focus, and saving is
    /// never one of them.
    fn on_command(&self, event: &mut UIEvent) {
        let Some(level) = self.top() else {
            return;
        };
        let is_run = event.kind == EventKind::ExecuteCommand;
        let is_ours = match event.command.as_deref() {
            Some("save") if !level.is_read_only || self.is_dirty() => {
                if is_run {
                    self.save_or_say();
                }
                true
            }
            Some("undo") => {
                let undo = |view: &mut GraphView, graph: &mut GraphModel| {
                    let can = !view.read_only && view.history().undo_name().is_some();
                    can && (!is_run || view.undo(graph))
                };
                level.with(undo) == Some(true)
            }
            Some("redo") => {
                let redo = |view: &mut GraphView, graph: &mut GraphModel| {
                    let can = !view.read_only && view.history().can_redo();
                    can && (!is_run || view.redo(graph))
                };
                level.with(redo) == Some(true)
            }
            _ => false,
        };
        if is_ours {
            event.stop_propagation();
        }
    }

    /// `onGraphViewDragPerform` — a graph out of the resources.
    fn on_drop(&self, event: &mut UIEvent) {
        let dragged = event.drag.as_ref().and_then(Drag::object::<Value>);
        let dragged = dragged.and_then(|dragged| DraggingGraph::deserialize(dragged).ok());
        let (Some(dragged), Some(level)) = (dragged, self.top()) else {
            return;
        };
        let Some(link) = CanvasLink::new(&level.canvas) else {
            return;
        };
        event.stop_propagation();
        let at = level.canvas.to_local(event.position);
        let own_path = level.document.origin.path();
        link.attempt(|view, graph| {
            view.own_path = own_path;
            view.drop_graph(graph, &dragged.path, at)
        });
    }
}

impl Drop for GraphEditorView {
    fn drop(&mut self) {
        self.listening.get_mut().unsubscribe();
    }
}

impl Widget for GraphEditorView {
    fn element_name(&self) -> &str {
        "graph-editor-view"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.add_class("__graph-editor-view__");
        element.set_focusable(true);
        element.layout().flex_direction(FlexDirection::Column);
        element.add_child(&self.header);
        element.add_child(&self.body);
        self.look();
        if let Some(button) = self.save_button.widget::<Button>() {
            button.on_click(method(element, |own: &Self, _| {
                own.save_or_say();
            }));
        }
        let own = element.downgrade();
        self.listening
            .replace(self.tools.registry.on_saved(move |path| {
                let own = own.upgrade();
                if let Some(own) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    own.on_saved(path);
                }
            }));
        for kind in [EventKind::ValidateCommand, EventKind::ExecuteCommand] {
            element.on(kind, method(element, Self::on_command));
        }
        element.on(EventKind::DragPerform, method(element, Self::on_drop));
        element.on(
            EventKind::Tick,
            method(element, |own: &Self, event| {
                let ticks = event.current.ui().map_or(0, |ui| ui.ticks());
                if ticks.is_multiple_of(TICKS) {
                    own.look();
                }
            }),
        );
    }
}
