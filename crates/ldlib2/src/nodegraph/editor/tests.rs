//! For all of the package: files that are a map, and then files that are files.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

use glam::Vec2;
use serde_json::{Value, json};
use uuid::Uuid;

use super::*;
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::fixture::of;
use crate::gui::ui::widget::{ModularUI, UI, UIElement};
use crate::math::Size;
use crate::nodegraph::gui::fixture::{TestGraph, graph, kit, node, output, pair};
use crate::nodegraph::gui::{
    Command, GraphCanvas, GraphView, MenuChoice, PreferenceStore, Preferences, Request,
    WireRouteStyle,
};
use crate::nodegraph::{
    GraphModel, PortDirection, SubgraphTarget, TypeHandle, VariableCreationInfos, VariableKind,
};
use crate::syncdata::PersistedSerializable;

/// A variable that others see as a port.
fn expose(graph: &mut GraphModel, name: &str, kind: VariableKind) -> Uuid {
    let infos = VariableCreationInfos::new(name, TypeHandle::FLOAT, kind);
    graph.create_variable(infos).unwrap()
}

/// A node for the graph at `path`.
fn refer(graph: &mut GraphModel, path: &str) -> Uuid {
    let target = SubgraphTarget::External(path.into());
    graph
        .create_subgraph_node(target, "other", Vec2::new(200.0, 100.0))
        .unwrap()
}

/// An empty graph in this one, and a node that shows it.
fn inline(graph: &mut GraphModel, name: &str) -> (Uuid, Uuid) {
    let sub = graph.create_local_subgraph(None).unwrap();
    let sub = graph.add_local_subgraph(sub);
    let node = graph.create_subgraph_node(SubgraphTarget::Local(sub), name, Vec2::ZERO);
    (sub, node.unwrap())
}

fn inputs(graph: &GraphModel, node: Uuid) -> usize {
    graph.node(node).unwrap().ports(PortDirection::Input).len()
}

mod broadcast {
    use super::*;

    #[test]
    fn everybody_is_told_until_they_unsubscribe() {
        let registry = SubgraphRegistry::default();
        registry.notify_saved("a");
        let heard: Rc<RefCell<Vec<String>>> = Rc::default();
        let listen = |who: &'static str| {
            let heard = Rc::clone(&heard);
            registry.on_saved(move |path| heard.borrow_mut().push(format!("{who} {path}")))
        };
        let (mut first, _second) = (listen("first"), listen("second"));
        // A clone is the same.
        registry.clone().notify_saved("a");
        assert_eq!(heard.take(), ["first a", "second a"]);
        first.unsubscribe();
        first.unsubscribe();
        registry.notify_saved("b");
        assert_eq!(heard.take(), ["second b"]);
    }

    #[test]
    fn a_listener_may_leave_while_it_is_told() {
        let registry = SubgraphRegistry::default();
        let own = Rc::new(RefCell::new(None));
        let calls = Rc::new(Cell::new(0));
        let (slot, count, again) = (Rc::clone(&own), Rc::clone(&calls), registry.clone());
        own.replace(Some(registry.on_saved(move |path| {
            count.set(count.get() + 1);
            if let Some(mut own) = slot.take() {
                crate::syncdata::Subscription::unsubscribe(&mut own);
                again.notify_saved(path);
            }
        })));
        registry.notify_saved("a");
        registry.notify_saved("a");
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn a_graph_without_a_view_follows() {
        let shown = Rc::new(RefCell::new(Rc::new(graph())));
        let source = Rc::clone(&shown);
        let mut outer = graph();
        outer.set_resolver(Some(Rc::new(move |path| {
            (path == "a").then(|| Rc::clone(&source.borrow()))
        })));
        let node = refer(&mut outer, "a");
        let lost = refer(&mut outer, "nowhere");
        let outer = Rc::new(RefCell::new(outer));
        let registry = SubgraphRegistry::default();
        let mut following = registry.register(&outer);

        let mut saved = graph();
        expose(&mut saved, "in", VariableKind::Input);
        shown.replace(Rc::new(saved));
        registry.notify_saved("nobody knows it");
        registry.notify_saved("nowhere");
        assert_eq!(inputs(&outer.borrow(), node), 0);
        // One that is in use is passed over, and hears of the next.
        let busy = outer.borrow_mut();
        registry.notify_saved("a");
        drop(busy);
        assert_eq!(inputs(&outer.borrow(), node), 0);
        registry.notify_saved("a");
        assert_eq!(inputs(&outer.borrow(), node), 1);
        assert_eq!(inputs(&outer.borrow(), lost), 0);

        shown.replace(Rc::new(graph()));
        following.unsubscribe();
        registry.notify_saved("a");
        assert_eq!(inputs(&outer.borrow(), node), 1);
        let _following = registry.register(&outer);
        drop(outer);
        registry.notify_saved("a");
    }
}

/// Graphs by their paths, and what becomes of them.
#[derive(Default)]
struct Files {
    saved: RefCell<BTreeMap<String, Value>>,
    locked: RefCell<Vec<String>>,
    is_full: Cell<bool>,
    writes: RefCell<Vec<String>>,
}

struct File(Rc<Files>, String);

impl Files {
    fn put(&self, path: &str, graph: &GraphModel) {
        self.saved
            .borrow_mut()
            .insert(path.to_owned(), graph.to_value());
    }

    fn read(self: &Rc<Self>, path: &str) -> Option<GraphModel> {
        let saved = self.saved.borrow().get(path)?.clone();
        let mut graph = graph();
        let files = Rc::clone(self);
        graph.set_resolver(Some(Rc::new(move |path| files.read(path).map(Rc::new))));
        graph.load_value(&saved);
        Some(graph)
    }

    fn origin(self: &Rc<Self>, path: &str) -> Rc<dyn GraphOrigin> {
        Rc::new(File(Rc::clone(self), path.to_owned()))
    }
}

impl GraphOrigin for File {
    fn path(&self) -> Option<String> {
        Some(self.1.clone())
    }

    fn is_writable(&self) -> bool {
        !self.0.locked.borrow().contains(&self.1)
    }

    fn load(&self) -> Option<GraphModel> {
        self.0.read(&self.1)
    }

    fn save(&self, graph: &GraphModel) -> bool {
        if self.0.is_full.get() {
            return false;
        }
        self.0.writes.borrow_mut().push(self.1.clone());
        self.0.put(&self.1, graph);
        true
    }
}

/// An editor for graphs on a screen of 600 by 400.
struct Bench {
    files: Rc<Files>,
    tools: GraphTools,
    element: UIElement,
    ui: ModularUI,
}

fn scratch_preferences() -> PreferenceStore {
    let name = format!("ldlib2-graph-editor-{}.json", Uuid::new_v4());
    PreferenceStore::open(std::env::temp_dir().join(name))
}

impl Bench {
    fn new(files: Files) -> Self {
        let files = Rc::new(files);
        let found = Rc::clone(&files);
        let tools = GraphTools {
            find: Rc::new(move |path| {
                let is_there = found.saved.borrow().contains_key(path);
                is_there.then(|| found.origin(path))
            }),
            ..GraphTools::new(&kit(), scratch_preferences())
        };
        Self::with(files, tools)
    }

    /// Another one, of the same files and with the same registry.
    fn beside(&self) -> Self {
        Self::with(Rc::clone(&self.files), self.tools.clone())
    }

    fn with(files: Rc<Files>, tools: GraphTools) -> Self {
        let element = tools.kit.element(GraphEditorView::new(&tools));
        element.layout().width(600.0).height(400.0);
        let ui = ModularUI::new(UI::new(element.clone(), Vec::new()), Instant::now());
        ui.init(Size::of(600, 400));
        Self {
            files,
            tools,
            element,
            ui,
        }
    }

    fn view(&self) -> &GraphEditorView {
        of(&self.element)
    }

    #[track_caller]
    fn open(&self, path: &str) {
        assert!(self.view().load(self.files.origin(path)));
        self.ticks(2);
    }

    fn ticks(&self, count: u32) {
        for _ in 0..count {
            self.ui.tick();
            self.ui.settle();
        }
    }

    /// Something with the canvas that is shown.
    #[track_caller]
    fn with_canvas<R>(&self, run: impl FnOnce(&mut GraphView, &mut GraphModel) -> R) -> R {
        let canvas = self.view().canvas().expect("a canvas");
        let canvas: &GraphCanvas = of(&canvas);
        canvas.with(run).expect("it is free")
    }

    /// An edit, as the user makes one.
    #[track_caller]
    fn add_variable(&self, name: &str) {
        let infos = VariableCreationInfos::new(name, TypeHandle::FLOAT, VariableKind::Input);
        let command = Command::CreateVariable(infos);
        self.with_canvas(|view, graph| view.dispatch(graph, command))
            .unwrap();
    }

    fn variables(&self, path: &str) -> usize {
        self.files.read(path).unwrap().variables().count()
    }

    fn is_button_shown(&self) -> bool {
        self.view().save_button.is_displayed()
    }
}

mod levels {
    use super::*;

    #[test]
    fn without_a_graph_there_is_nothing_to_do() {
        let bench = Bench::new(Files::default());
        let view = bench.view();
        assert!(!view.load(bench.files.origin("missing")));
        assert!(view.canvas().is_none() && view.path().is_empty());
        assert!(!view.enter(Uuid::new_v4()) && !view.pop_to(0) && !view.is_dirty());
        assert!(!view.enter_graph(bench.files.origin("missing"), "x"));
        assert!(view.save() && bench.files.writes.borrow().is_empty());
        assert!(!bench.is_button_shown());
        for command in ["save", "undo", "redo"] {
            assert!(!bench.ui.dispatch_command(command), "{command}");
        }
        bench.ticks(25);

        // One that is there is not left for one that is not.
        bench.files.put("a", &graph());
        bench.open("a");
        assert!(!view.load(bench.files.origin("missing")) && view.canvas().is_some());
        view.clear();
        assert!(view.canvas().is_none());
    }

    #[test]
    fn a_graph_in_it_is_a_level_further_in() {
        let mut root = graph();
        pair(&mut root);
        let (sub, node) = inline(&mut root, "Inner");
        let (_, deeper) = root
            .edit_local_subgraph(sub, |sub| inline(sub, "Deeper"))
            .unwrap();
        let bench = Bench::new(Files::default());
        bench.files.put("a", &root);
        bench.open("a");
        let view = bench.view();
        assert_eq!(view.path(), ["graph.breadcrumb.root"]);
        let first = view.canvas().unwrap();
        bench.with_canvas(|view, _| {
            view.viewport.set_scale(0.5);
            view.viewport.set_offset(Vec2::new(7.0, 9.0));
        });

        // As a double click on the node asks for it.
        let enter = |node| MenuChoice::Ask(Request::Enter(node));
        let game = Rc::clone(&bench.tools.kit.game);
        bench
            .with_canvas(|view, graph| view.choose(graph, enter(node), &*game))
            .unwrap();
        assert_eq!(view.path(), ["graph.breadcrumb.root", "Inner"]);
        assert!(view.canvas() != Some(first.clone()) && first.ui().is_none());
        assert_eq!(bench.with_canvas(|_, graph| graph.uid()), sub);
        assert!(view.enter(deeper) && view.path().len() == 3);
        bench.ticks(2);
        assert!(view.canvas().unwrap().size().cmpgt(Vec2::ZERO).all());

        // By the breadcrumb, to the first.
        let crumb = bench.element.select(".__graph-breadcrumb_segment__");
        assert_eq!(crumb.len(), 2);
        let at = crumb[0].position() + crumb[0].size() / 2.0;
        assert!(crumb[0].size().cmpgt(Vec2::ZERO).all(), "it can be clicked");
        bench.ui.mouse_moved(at);
        bench.ui.mouse_pressed(at, 0);
        bench.ui.mouse_released(at, 0, Instant::now());
        assert_eq!(view.path().len(), 1);
        assert!(view.canvas() == Some(first) && !view.pop_to(0));
        let seen = bench.with_canvas(|view, _| (view.viewport.scale(), view.viewport.offset()));
        assert_eq!(seen, (0.5, Vec2::new(7.0, 9.0)), "as it was left");
    }

    #[test]
    fn a_node_that_leads_nowhere_is_not_entered() {
        let mut root = graph();
        let [plain, ..] = pair(&mut root);
        let missing = refer(&mut root, "missing");
        let bench = Bench::new(Files::default());
        bench.files.put("a", &root);
        bench.open("a");
        let view = bench.view();
        let canvas = view.canvas();
        for node in [plain, missing, Uuid::new_v4()] {
            assert!(!view.enter(node));
        }
        assert!(view.canvas() == canvas && view.path().len() == 1);
        // Once it is there it can be.
        bench.files.put("missing", &graph());
        assert!(view.enter(missing));
        assert_eq!(view.path(), ["graph.breadcrumb.root", "other"]);
    }

    #[test]
    fn what_is_only_shown_is_so_all_the_way_in() {
        let mut root = graph();
        let (_, inner) = inline(&mut root, "Inner");
        let other = refer(&mut root, "b");
        let files = Files::default();
        files.locked.borrow_mut().push("a".to_owned());
        let bench = Bench::new(files);
        bench.files.put("a", &root);
        bench.files.put("b", &graph());
        bench.open("a");
        let view = bench.view();
        for node in [inner, other] {
            assert!(view.is_read_only() && !bench.is_button_shown());
            assert!(view.enter(node) && view.is_read_only());
            let note = Command::CreateStickyNote(Vec2::ZERO);
            assert!(bench.with_canvas(|view, graph| view.dispatch(graph, note).is_err()));
            view.pop_to(0);
        }
        assert!(!bench.ui.dispatch_command("save") && !view.is_dirty());

        // By itself it can be edited. From one that can, one that cannot is only shown.
        bench.open("b");
        assert!(!view.is_read_only() && bench.is_button_shown());
        assert!(view.enter_graph(bench.files.origin("a"), "a") && view.is_read_only());
    }
}

mod saving {
    use super::*;

    /// `a` with a graph in it and a node for `b`, which has a graph in it, too.
    fn two() -> (Bench, [Uuid; 3]) {
        let mut other = graph();
        let (_, in_other) = inline(&mut other, "In b");
        let mut root = graph();
        let (_, inner) = inline(&mut root, "In a");
        let node = refer(&mut root, "b");
        let bench = Bench::new(Files::default());
        bench.files.put("b", &other);
        bench.files.put("a", &root);
        bench.open("a");
        (bench, [inner, node, in_other])
    }

    #[test]
    fn a_graph_goes_to_the_file_it_is_from() {
        let (bench, [inner, other, in_other]) = two();
        let view = bench.view();
        assert!(!view.is_dirty() && !view.save_button.is_active());
        assert!(view.enter(inner));
        bench.add_variable("x");
        assert!(view.is_dirty() && view.save());
        assert_eq!(bench.files.writes.take(), ["a"]);
        view.pop_to(0);

        assert!(view.enter(other));
        bench.add_variable("y");
        assert!(view.save() && !view.is_dirty());
        assert_eq!(
            (bench.files.writes.take(), bench.variables("b")),
            (vec!["b".into()], 1)
        );

        // In Java this writes `a`, which has not changed.
        assert!(view.enter(in_other));
        bench.add_variable("z");
        assert!(view.save() && !view.is_dirty());
        assert_eq!(bench.files.writes.take(), ["b"]);
        let written = bench.files.read("b").unwrap();
        assert_eq!(written.local_subgraphs()[0].variables().count(), 1);

        // What shows it has a port more, and has not changed for that.
        view.pop_to(0);
        assert_eq!(bench.with_canvas(|_, graph| inputs(graph, other)), 1);
        assert!(!view.is_dirty() && view.save() && bench.files.writes.take().is_empty());
    }

    #[test]
    fn what_was_left_unsaved_is_still_there() {
        let (bench, [_, other, _]) = two();
        let view = bench.view();
        assert!(view.enter(other));
        bench.add_variable("y");
        view.pop_to(0);
        assert!(view.is_dirty(), "though this graph is not");
        assert!(view.enter(other));
        assert_eq!(bench.with_canvas(|_, graph| graph.variables().count()), 1);
        view.pop_to(0);
        bench.add_variable("x");
        assert!(view.save() && !view.is_dirty());
        assert_eq!(bench.files.writes.take(), ["b", "a"], "what is shown first");
        assert_eq!((bench.variables("a"), bench.variables("b")), (1, 1));
        // Taking an edit back is as good as saving.
        bench.add_variable("w");
        assert!(view.is_dirty() && bench.with_canvas(|view, graph| view.undo(graph)));
        assert!(!view.is_dirty());
    }

    #[test]
    fn one_that_cannot_be_written_is_not_taken_for_saved() {
        let (bench, _) = two();
        let view = bench.view();
        bench.add_variable("x");
        bench.ticks(21);
        assert!(view.shows_dirty() && view.save_button.is_active());
        bench.files.is_full.set(true);
        assert!(!view.save() && view.is_dirty());
        assert!(bench.ui.select("dialog").is_empty());
        // The user is told.
        assert!(bench.ui.dispatch_command("save"));
        assert_eq!(bench.ui.select("dialog").len(), 1);
        assert!(view.is_dirty() && bench.variables("a") == 0);

        bench.files.is_full.set(false);
        assert!(view.save() && !view.shows_dirty() && !view.save_button.is_active());
        assert_eq!(bench.variables("a"), 1);
    }

    #[test]
    fn commands_reach_it_from_the_header() {
        let (bench, _) = two();
        let view = bench.view();
        bench.element.focus();
        assert!(!bench.ui.dispatch_command("undo"));
        bench.add_variable("x");
        assert!(bench.ui.dispatch_command("undo") && !view.is_dirty());
        assert!(!bench.ui.dispatch_command("undo") && bench.ui.dispatch_command("redo"));
        assert!(view.is_dirty() && !bench.ui.dispatch_command("redo"));
        assert!(bench.ui.dispatch_command("save") && !view.is_dirty());
        assert!(!bench.ui.dispatch_command("find"));
        assert!(view.save_button.widget::<Button>().is_some());
    }

    #[test]
    fn how_a_canvas_is_set_up_is_kept_for_its_kind() {
        let (bench, _) = two();
        let game = Rc::clone(&bench.tools.kit.game);
        let choice = MenuChoice::SetWireStyle(WireRouteStyle::Straight);
        bench
            .with_canvas(|view, graph| view.choose(graph, choice, &*game))
            .unwrap();
        bench.ticks(21);
        let kept = Preferences {
            wire_style: WireRouteStyle::Straight,
            ..Preferences::default()
        };
        assert_eq!(bench.tools.preferences.borrow().get("Test"), kept);
        let other = bench.beside();
        other.open("b");
        let set_up = |bench: &Bench| bench.with_canvas(|view, _| view.preferences);
        assert_eq!(set_up(&other), kept);

        // Those that are open go by what was chosen last, and none puts back what it was opened with.
        let loose = Preferences {
            snap_to_grid: false,
            ..kept
        };
        let (_, inner) = other.with_canvas(|_, graph| inline(graph, "Inner"));
        assert!(other.view().enter(inner));
        other.with_canvas(|view, _| view.preferences = loose);
        other.ticks(21);
        other.view().pop_to(0);
        bench.ticks(21);
        other.ticks(21);
        assert_eq!(bench.tools.preferences.borrow().get("Test"), loose);
        assert_eq!((set_up(&other), set_up(&bench)), (loose, loose));
    }
}

mod others {
    use super::*;

    #[test]
    fn a_graph_that_is_saved_elsewhere_is_read_again() {
        let mut other = graph();
        let (sub, inner) = inline(&mut other, "Inner");
        let mut root = graph();
        let node = refer(&mut root, "b");
        let bench = Bench::new(Files::default());
        bench.files.put("b", &other);
        bench.files.put("a", &root);
        let beside = bench.beside();
        bench.open("a");
        beside.open("b");
        beside.with_canvas(|view, _| view.viewport.set_scale(0.5));
        assert!(beside.view().enter(inner));

        // Out of the one that shows it.
        assert!(bench.view().enter(node));
        bench.add_variable("x");
        assert!(bench.view().save());
        assert_eq!(beside.view().path().len(), 2, "it still has that graph");
        beside.view().pop_to(0);
        let seen = beside.with_canvas(|view, graph| {
            let can_undo = view.history().undo_name().is_some();
            (graph.variables().count(), view.viewport.scale(), can_undo)
        });
        assert_eq!(seen, (1, 0.5, false));
        assert!(!beside.view().is_dirty());

        // Without the graph one is in, one is back where it was.
        assert!(beside.view().enter(inner));
        let without = Command::Delete(vec![inner]);
        bench
            .with_canvas(|view, graph| view.dispatch(graph, without))
            .unwrap();
        assert!(bench.with_canvas(|_, graph| graph.local_subgraph(sub).is_none()));
        assert!(bench.view().save());
        assert_eq!(beside.view().path().len(), 1);
    }

    #[test]
    fn but_not_over_what_somebody_did_to_it() {
        let bench = Bench::new(Files::default());
        bench.files.put("a", &graph());
        let beside = bench.beside();
        bench.open("a");
        beside.open("a");
        beside.add_variable("mine");
        bench.add_variable("x");
        bench.add_variable("y");
        assert!(bench.view().save());
        assert_eq!(beside.with_canvas(|_, graph| graph.variables().count()), 1);
        assert!(beside.view().is_dirty());
        // Nor does saving one read it again, and lose its undo.
        assert!(bench.with_canvas(|view, _| view.history().undo_name().is_some()));
        // One that is gone when it is said to be saved stays.
        assert!(beside.view().save());
        bench.files.saved.borrow_mut().clear();
        bench.tools.registry.notify_saved("a");
        assert!(bench.view().canvas().is_some());
    }

    #[test]
    fn nothing_holds_a_view_that_is_gone() {
        let mut root = graph();
        let (_, inner) = inline(&mut root, "Inner");
        let bench = Bench::new(Files::default());
        bench.files.put("a", &root);
        bench.open("a");
        assert!(bench.view().enter(inner));
        bench.add_variable("x");
        let Bench {
            tools, element, ui, ..
        } = bench;
        let parts: Vec<_> = element.flatten().iter().map(UIElement::downgrade).collect();
        drop((element, ui));
        assert!(parts.iter().all(|part| part.upgrade().is_none()));
        tools.registry.notify_saved("a");
    }
}

mod library {
    use super::super::resource::resource_kind;
    use super::*;
    use crate::editor::resource::fixture::Folders;
    use crate::editor::resource::{ResourceLibrary, ResourcePath};
    use crate::editor::ui::View;
    use crate::nodegraph::{Graph, GraphResolver, NodeType, TypeHandles};
    use crate::registry::RegistryError;

    /// A kind of graph with a setting beside it, which its graphs share.
    struct Kind(&'static str, Rc<Cell<i32>>);

    fn kind(name: &'static str) -> Kind {
        Kind(name, Rc::new(Cell::new(1)))
    }

    /// The same nodes under another name.
    struct Named(&'static str, TestGraph);

    impl Graph for Named {
        fn name(&self) -> &str {
            self.0
        }

        fn support_nodes(&self) -> &[NodeType] {
            self.1.support_nodes()
        }

        fn types(&self) -> &TypeHandles {
            self.1.types()
        }
    }

    impl GraphResource for Kind {
        fn name(&self) -> &str {
            self.0
        }

        fn graph(&self) -> Rc<dyn Graph> {
            Rc::new(Named(self.0, TestGraph::default()))
        }

        fn write(&self, graph: &GraphModel) -> Value {
            json!({ "settings": self.1.get(), "graph": graph.to_value() })
        }

        fn read(&self, saved: &Value, resolver: Option<GraphResolver>) -> Option<GraphModel> {
            let mut graph = self.create();
            graph.set_resolver(resolver);
            let saved = saved.get("graph").filter(|saved| saved.is_object())?;
            graph.load_value(saved);
            Some(graph)
        }
    }

    struct Fixture {
        graphs: Rc<GraphLibrary>,
        mine: Rc<ResourceLibrary>,
        other: Rc<ResourceLibrary>,
        settings: Rc<Cell<i32>>,
        folders: Folders,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let folders = Folders::new(name);
            let preferences = Rc::new(RefCell::new(scratch_preferences()));
            let graphs = GraphLibrary::new(&kit(), SubgraphRegistry::default(), &preferences);
            let settings = Rc::new(Cell::new(1));
            let add = |name| {
                let kind = Kind(name, Rc::clone(&settings));
                graphs.add(Rc::new(kind), &folders.files).unwrap()
            };
            let (mine, other) = (add("mine"), add("other"));
            Self {
                settings,
                graphs,
                mine,
                other,
                folders,
            }
        }

        /// Writes a graph into the folder everybody has.
        fn put(&self, library: &ResourceLibrary, name: &str, graph: &GraphModel) -> ResourcePath {
            let provider = library.writable().remove(0);
            let path = provider.path_for(name).unwrap();
            let kind = kind("mine");
            provider.set(&path, kind.write(graph)).unwrap();
            path
        }

        fn model(&self, name: &'static str) -> GraphModel {
            let mut graph = kind(name).create();
            graph.set_resolver(Some(self.graphs.resolver(name)));
            graph
        }

        fn view(&self, path: &ResourcePath) -> Option<View> {
            self.graphs.view(&self.mine.open_path(path)?)
        }
    }

    #[test]
    fn a_kind_of_graph_is_a_kind_of_resource() {
        let resource: Rc<dyn GraphResource> = Rc::new(kind("mine"));
        let kind = resource_kind(&resource);
        assert_eq!(kind.suffix(), ".mine.json");
        let [preset] = &kind.presets[..] else {
            panic!("there is one to begin with");
        };
        let (first, second) = ((preset.make)(), (preset.make)());
        assert_ne!(first, second, "each has a uid of its own");
        assert!(resource.read(&first, None).is_some());
        assert_eq!((kind.read)(&first), Some(first));
        for wrong in [json!(null), json!(3), json!("graph"), json!([])] {
            assert_eq!((kind.read)(&wrong), None);
            assert!(resource.read(&wrong, None).is_none());
        }
        let path = ResourcePath::parse("file(./a/b.mine.json)").unwrap();
        let dragged = (kind.payload)(&path, &json!({}));
        let dragged: DraggingGraph = serde_json::from_value(dragged).unwrap();
        assert_eq!(dragged.path, "file(./a/b.mine.json)");
        // The one that is there by default, which wraps nothing.
        struct Plain;
        impl GraphResource for Plain {
            fn name(&self) -> &str {
                "plain"
            }
            fn graph(&self) -> Rc<dyn Graph> {
                Rc::new(TestGraph::default())
            }
        }
        let mut graph = Plain.create();
        pair(&mut graph);
        let read = Plain.read(&Plain.write(&graph), None).unwrap();
        assert_eq!(read.to_value(), graph.to_value());
        assert!(Plain.read(&json!(null), None).is_none());
    }

    #[test]
    fn a_path_is_looked_up_among_all_kinds() {
        let test = Fixture::new("graph-lookup");
        let name_taken = test.graphs.add(Rc::new(kind("mine")), &test.folders.files);
        assert!(matches!(name_taken, Err(RegistryError::Taken(..))));
        let resolver = test.graphs.resolver("mine");
        // Libraries with nothing in them have nothing, and a text that is no path is none.
        assert!(test.mine.entries().is_empty());
        for path in [
            "",
            "a",
            "file(./a.mine.json)",
            "built-in(a)",
            "file(../../x.mine.json)",
        ] {
            assert!(resolver(path).is_none(), "{path}");
            assert!(test.graphs.open("mine", path).is_none(), "{path}");
        }

        let own = test.put(&test.mine, "a", &test.model("mine"));
        let foreign = test.put(&test.other, "b", &test.model("other"));
        let name_of = |path: &ResourcePath| {
            let found = resolver(&path.to_string());
            found.map(|graph| graph.graph().name().to_owned())
        };
        assert_eq!(name_of(&own).as_deref(), Some("mine"));
        assert_eq!(name_of(&foreign).as_deref(), Some("other"));
        // What is built in may be called the same in both. Then it is that of the kind that asks.
        for library in [&test.mine, &test.other] {
            let kind = &library.kind;
            let built_in =
                crate::editor::resource::Provider::built_in(kind, &test.folders.files, "built-in");
            assert!(built_in.register("same", &(kind.presets[0].make)()));
            library.add(built_in);
        }
        let same = ResourcePath::parse("built-in(same)").unwrap();
        assert_eq!(name_of(&same).as_deref(), Some("mine"));
        let other = test.graphs.resolver("other")(&same.to_string()).unwrap();
        assert_eq!(other.graph().name(), "other");
        assert!(
            !test
                .graphs
                .open("mine", &same.to_string())
                .unwrap()
                .is_writable()
        );

        // It keeps nothing alive.
        let weak = Rc::downgrade(&test.graphs);
        drop(test);
        assert!(weak.upgrade().is_none() && resolver(&own.to_string()).is_none());
    }

    #[test]
    fn a_graph_is_read_once_and_again_when_it_is_another() {
        let test = Fixture::new("graph-cache");
        let path = test.put(&test.mine, "a", &test.model("mine"));
        let resolver = test.graphs.resolver("mine");
        let first = resolver(&path.to_string()).unwrap();
        assert!(Rc::ptr_eq(&first, &resolver(&path.to_string()).unwrap()));
        let mut changed = test.model("mine");
        expose(&mut changed, "x", VariableKind::Input);
        test.put(&test.mine, "a", &changed);
        assert_eq!(resolver(&path.to_string()).unwrap().variables().count(), 1);
        // And when it shows another that was not there, or is another by now.
        let mut around = test.model("mine");
        let shown = refer(
            &mut around,
            "file(./ldlib2/assets/ldlib2/resources/global/late.mine.json)",
        );
        let around = test.put(&test.mine, "around", &around).to_string();
        let ports = || inputs(&resolver(&around).unwrap(), shown);
        assert_eq!(ports(), 0);
        let late = test.put(&test.mine, "late", &changed);
        assert_eq!(
            late.to_string(),
            "file(./ldlib2/assets/ldlib2/resources/global/late.mine.json)"
        );
        assert_eq!(ports(), 1);
        test.put(&test.mine, "late", &test.model("mine"));
        assert_eq!(ports(), 0);
        // Something that is no graph after all.
        let provider = test.mine.writable().remove(0);
        provider.set(&path, json!({ "settings": 1 })).unwrap();
        assert!(resolver(&path.to_string()).is_none());
        assert!(
            test.graphs
                .open("mine", &path.to_string())
                .unwrap()
                .load()
                .is_none()
        );
        assert!(test.view(&path).is_none());
    }

    #[test]
    fn a_graph_on_the_way_to_itself_ends() {
        let test = Fixture::new("graph-cycle");
        let paths = ["a", "b"].map(|name| test.put(&test.mine, name, &test.model("mine")));
        for (own, other) in [(0, 1), (1, 0)] {
            let mut graph = test.model("mine");
            expose(&mut graph, "x", VariableKind::Input);
            refer(&mut graph, &paths[other].to_string());
            test.put(&test.mine, ["a", "b"][own], &graph);
        }
        for path in &paths {
            let read = test.graphs.resolver("mine")(&path.to_string()).unwrap();
            let shown = read.nodes().next().unwrap().uid;
            assert_eq!(inputs(&read, shown), 1, "{path}");
        }
    }

    #[test]
    fn a_view_writes_the_resource_wherever_that_is_by_now() {
        let test = Fixture::new("graph-view");
        let path = test.put(&test.mine, "a", &test.model("mine"));
        let resource = test.mine.open_path(&path).unwrap();
        let view = test.graphs.view(&resource).unwrap();
        let (element, unsaved) = (view.element.clone(), view.unsaved.clone().unwrap());
        let own: &GraphEditorView = of(&element);
        let title = || view.title().0[0].content.clone();
        let edit = |name: &str| {
            let infos = VariableCreationInfos::new(name, TypeHandle::FLOAT, VariableKind::Input);
            let canvas = own.canvas().unwrap();
            let canvas: &GraphCanvas = of(&canvas);
            let done = canvas
                .with(|view, graph| view.dispatch(graph, Command::CreateVariable(infos)).is_ok());
            assert_eq!(done, Some(true));
        };
        assert!(title() == "a" && !(unsaved.is_dirty)());
        let ui = ModularUI::new(UI::new(element.clone(), Vec::new()), Instant::now());
        ui.init(Size::of(400, 300));
        edit("x");
        (0..21).for_each(|_| ui.tick());
        assert!(title() == "a *" && (unsaved.is_dirty)());

        // What is beside the graph is as much a part of the file.
        assert!((unsaved.save)() && !(unsaved.is_dirty)());
        test.settings.set(2);
        assert!((unsaved.is_dirty)() && (unsaved.save)() && !(unsaved.is_dirty)());
        let written = test.mine.get(&path).unwrap();
        assert_eq!(written["settings"], json!(2));

        // Renamed while it is open.
        edit("y");
        let provider = test.mine.writable().remove(0);
        let to = provider.path_for("b").unwrap();
        provider.rename(&path, &to).unwrap();
        let [from, now] = [&path, &to].map(|path| provider.file_of(path).unwrap());
        test.mine.relocate(&from, &now);
        assert!((unsaved.save)() && title() == "b");
        assert!(provider.get(&path).is_none());
        let written = provider.get(&to).unwrap();
        assert_eq!(written["settings"], json!(2), "with what is beside it");
        assert_eq!(
            kind("mine")
                .read(&written, None)
                .unwrap()
                .variables()
                .count(),
            2
        );

        // Once it was removed, saving does not bring it back.
        provider.remove(&to).unwrap();
        edit("z");
        assert!(ui.select("dialog").is_empty());
        assert!(!(unsaved.save)() && (unsaved.is_dirty)());
        assert_eq!(ui.select("dialog").len(), 1, "and that is said");
        assert!(provider.get(&to).is_none());
        drop((view, element, ui));
        assert!(!(unsaved.is_dirty)() && !(unsaved.save)(), "it is gone");
    }

    #[test]
    fn a_graph_nobody_lists_is_opened_by_its_path() {
        let test = Fixture::new("graph-loose");
        let value = kind("other").write(&test.model("other"));
        test.folders
            .resource("ldlib2/far/c.other.json", "other", value);
        let path = "file(./ldlib2/far/c.other.json)";
        let origin = test.graphs.open("mine", path).unwrap();
        assert_eq!(origin.path().as_deref(), Some(path));
        let mut graph = origin.load().unwrap();
        node(&mut graph, "Add", 0.0, 0.0);
        assert!(origin.is_writable() && origin.save(&graph));
        let resolved = test.graphs.resolver("mine")(path).unwrap();
        assert_eq!(resolved.nodes().count(), 1);
        assert!(resolved.port(&output(Uuid::nil(), "out")).is_none());
    }
}
