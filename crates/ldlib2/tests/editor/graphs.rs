//! `TestGraphToolkit` — graphs among the resources of an editor. In Java that only opens one, and somebody looks
//! at it. Here it is what they would do there: open a graph out of the panel or the browser, go into another from
//! it, save, close, and open it again.
//!
//! What a view does by itself is tested where it is, in `src/nodegraph/editor`. This is about all of it at once,
//! over files.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use glam::Vec2;
use ldlib2::editor::resource::{
    ProviderPanel, ResourceLibrary, ResourcePanel, ResourcePath, Resources,
};
use ldlib2::editor::settings::pages::FOLLOW_GAME;
use ldlib2::editor::ui::area::DockArea;
use ldlib2::editor::ui::resource_host::EditorResources;
use ldlib2::editor::ui::shell::Editor;
use ldlib2::editor::ui::window::EditorWindow;
use ldlib2::editor::ui::{View, ViewId};
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::widget::{Modifiers, UIElement};
use ldlib2::nodegraph::editor::{GraphEditorView, GraphLibrary, GraphResource, SubgraphRegistry};
use ldlib2::nodegraph::gui::{Command, GraphCanvas, GraphView, PreferenceStore};
use ldlib2::nodegraph::{
    Graph, GraphModel, Node, NodeType, PortDefinitionContext, PortDirection, SubgraphTarget,
    TypeHandle, TypeHandles, VariableCreationInfos, VariableKind,
};
use ldlib2::syncdata::PersistedSerializable;
use ldlib2::uitest::TestContext;
use ldlib2::utils::assets::AssetFiles;
use uuid::Uuid;

use crate::desk::{Desk, Done, of, scenario};
use crate::desktop::{Fixture, GAME_SCALE, change, editor_of};
use crate::folders::Folders;

const CTRL: Modifiers = Modifiers {
    shift: false,
    ctrl: true,
    alt: false,
};
const DIALOG: &str = "dialog";

struct Add;

impl Node for Add {
    fn display_name(&self) -> String {
        "Add".into()
    }

    fn define_ports(&self, context: &mut PortDefinitionContext<'_>) {
        context.add_input_port("a", TypeHandle::FLOAT);
        context.add_output_port("out", TypeHandle::FLOAT);
    }
}

struct Material {
    types: TypeHandles,
    nodes: Vec<NodeType>,
}

impl Graph for Material {
    fn name(&self) -> &str {
        "Material"
    }

    fn support_nodes(&self) -> &[NodeType] {
        &self.nodes
    }

    fn types(&self) -> &TypeHandles {
        &self.types
    }
}

/// A kind of resource that is one of those.
struct Materials;

impl GraphResource for Materials {
    fn name(&self) -> &str {
        "material"
    }

    fn graph(&self) -> Rc<dyn Graph> {
        Rc::new(Material {
            types: TypeHandles::with_builtins(),
            nodes: vec![NodeType::new("Add", Add)],
        })
    }
}

/// `editor.loadProject`, of one with materials. Two of them: `outer` with two nodes, and one for `inner`.
struct World {
    library: Rc<ResourceLibrary>,
    outer: ResourcePath,
    inner: ResourcePath,
    /// The node in `outer` that shows the other.
    shown: Uuid,
}

impl World {
    fn new(
        kit: &Toolkit,
        host: &Rc<EditorResources>,
        files: &Rc<AssetFiles>,
        mut resources: Resources,
    ) -> Self {
        let file = files.mounts.game().join("config").join("graph_view.json");
        let preferences = Rc::new(RefCell::new(PreferenceStore::open(file)));
        let graphs = GraphLibrary::new(kit, SubgraphRegistry::default(), &preferences);
        let library = graphs.add(Rc::new(Materials), files).unwrap();
        assert!(resources.add(&library));
        graphs.install(host);

        let provider = library.writable().remove(0);
        let path = |name| provider.path_for(name).unwrap();
        let (outer, inner) = (path("outer"), path("inner"));
        let put = |path, graph: &GraphModel| provider.set(path, Materials.write(graph)).unwrap();
        // The second time they are there already.
        if !provider.has(&outer) {
            put(&inner, &Materials.create());
            let mut graph = Materials.create();
            for x in [0.0, 300.0] {
                graph.create_node("Add", Vec2::new(x, 0.0)).unwrap();
            }
            let target = SubgraphTarget::External(inner.to_string());
            graph.create_subgraph_node(target, "inner", Vec2::new(0.0, 200.0));
            put(&outer, &graph);
        }
        host.load(&resources);
        let graph = Materials
            .read(&provider.get(&outer).unwrap(), None)
            .unwrap();
        let is_it = |node: &&ldlib2::nodegraph::NodeModel| {
            matches!(node.kind, ldlib2::nodegraph::NodeKind::Subgraph { .. })
        };
        let shown = graph.nodes().find(is_it).unwrap().uid;
        Self {
            library,
            outer,
            inner,
            shown,
        }
    }

    fn in_desk(t: &TestContext, desk: &Desk) -> Self {
        desk.load_project(None);
        let resources = desk.resources.borrow().clone();
        desk.strip().clear();
        Self::new(&t.stage.tools, &desk.host, &desk.files, resources)
    }

    fn file(&self, path: &ResourcePath) -> PathBuf {
        path.file(&self.library.files.mounts).unwrap()
    }

    /// What is in the file of a graph, read from the disk.
    fn saved(&self, path: &ResourcePath) -> GraphModel {
        let value = self.library.kind.load(&self.file(path)).unwrap();
        Materials.read(&value, None).unwrap()
    }

    /// The panel of the materials, in front.
    fn panel(
        &self,
        t: &mut TestContext,
        desk: &Desk,
    ) -> Result<UIElement, ldlib2::uitest::Failure> {
        t.check("there is a tab for them", desk.strip().select("material"));
        t.frames(3)?;
        let panels = desk.element.select("resource-container");
        let is_it = |own: &&UIElement| Rc::ptr_eq(&of::<ResourcePanel>(own).library, &self.library);
        let own = panels.iter().find(is_it).expect("the materials");
        let provider = self.library.writable().remove(0);
        of::<ResourcePanel>(own).select(Some(&provider));
        t.frames(3)?;
        Ok(of::<ResourcePanel>(own).panel().unwrap())
    }
}

/// The views on graphs there are, the oldest first.
fn views(editor: &Editor) -> Vec<(ViewId, View)> {
    let all = editor.all_views().into_iter();
    let views = all.filter_map(|id| Some((id, editor.view(id)?)));
    views
        .filter(|(_, view)| view.element.widget::<GraphEditorView>().is_some())
        .collect()
}

fn title(view: &View) -> String {
    view.title().0.iter().map(|part| &*part.content).collect()
}

#[track_caller]
fn with_canvas<R>(view: &View, run: impl FnOnce(&mut GraphView, &mut GraphModel) -> R) -> R {
    let canvas = of::<GraphEditorView>(&view.element).canvas().unwrap();
    of::<GraphCanvas>(&canvas).with(run).unwrap()
}

#[track_caller]
fn add_input(view: &View, name: &str) {
    let infos = VariableCreationInfos::new(name, TypeHandle::FLOAT, VariableKind::Input);
    let command = Command::CreateVariable(infos);
    with_canvas(view, |view, graph| view.dispatch(graph, command)).unwrap();
}

fn zoom(view: &View) -> f32 {
    with_canvas(view, |view, _| view.viewport.scale())
}

fn inputs(graph: &GraphModel, node: Uuid) -> usize {
    graph.node(node).unwrap().ports(PortDirection::Input).len()
}

/// Presses the cross of a tab.
fn close(t: &mut TestContext, desk: &Desk, view: ViewId) -> Done {
    let tab = of::<DockArea>(&desk.editor().area).tab(view).unwrap();
    t.click(&tab.select(".__view_close-button__").remove(0))?;
    t.frames(2)
}

/// Opened out of the panel, edited two graphs deep, saved with the keys, closed, and opened again out of the
/// browser: what is in the files is what was done, and it is shown as it is the first time.
#[test]
fn a_graph_is_saved_and_opened_again() {
    scenario("graph_reopen", |t| {
        let desk = Desk::new(&t.stage.tools, Folders::new(), "ldlib2");
        desk.open(t)?;
        let world = World::in_desk(t, &desk);
        let editor = desk.editor();
        let panel = world.panel(t, &desk)?;
        let actions = &of::<ProviderPanel>(&panel).actions;
        t.check("the panel opens it", actions.open(&world.outer));
        t.frames(5)?;
        let [(id, view)] = &views(editor)[..] else {
            panic!("one view");
        };
        let is_in_front = || {
            let dock = editor.dock();
            dock.pane_of(*id).and_then(|pane| pane.selected()) == Some(*id)
        };
        t.check("it is in front", is_in_front());
        t.check_equals(
            "by the name of the resource",
            "outer".to_owned(),
            title(view),
        );
        let own = of::<GraphEditorView>(&view.element);
        let fitted = zoom(view);
        with_canvas(view, |view, _| view.viewport.set_scale(0.4));

        // Into the other one, by its node.
        let before = fs::read(world.file(&world.outer)).unwrap();
        t.check("it is entered", own.enter(world.shown));
        t.frames(3)?;
        t.check_equals(
            "the way there",
            vec!["graph.breadcrumb.root".to_owned(), "inner".to_owned()],
            own.path(),
        );
        add_input(view, "x");
        t.wait_ticks(21)?;
        t.check_equals("it says so", "outer *".to_owned(), title(view));
        t.check_equals("not yet", 0, world.saved(&world.inner).variables().count());
        own.canvas().unwrap().focus();
        t.key(i32::from(b'S'), CTRL)?;
        t.frames(2)?;
        t.check_count(DIALOG, 0);
        t.check_equals(
            "there it is",
            1,
            world.saved(&world.inner).variables().count(),
        );
        t.check(
            "the first one is not touched",
            before == fs::read(world.file(&world.outer)).unwrap(),
        );
        t.check_equals("and it is saved", "outer".to_owned(), title(view));

        // Back out, it is looked at as before, and the node has a port.
        own.pop_to(0);
        t.frames(2)?;
        t.check_equals("the zoom", 0.4, zoom(view));
        t.check_equals(
            "a port",
            1,
            with_canvas(view, |_, graph| inputs(graph, world.shown)),
        );

        // Nothing is lost, so nothing is asked.
        close(t, &desk, *id)?;
        t.check_count(DIALOG, 0);
        t.check("it is closed", views(editor).is_empty());

        // Again, from its file, and once more from the panel: it is there once.
        desk.browser().activate(&world.file(&world.outer));
        t.frames(5)?;
        t.check("the panel as well", actions.open(&world.outer));
        t.frames(5)?;
        let [(_, again)] = &views(editor)[..] else {
            panic!("one view");
        };
        t.check("it is another view", again.element != view.element);
        t.check_equals("all of it is shown, as at first", fitted, zoom(again));
        let (nodes, port) = with_canvas(again, |_, graph| {
            (graph.nodes().count(), inputs(graph, world.shown))
        });
        t.check_equals("what was in it, and the port", (3, 1), (nodes, port));
        t.check("as it is in the file", !again.is_dirty());
        let listed = world.library.entries().into_iter();
        let mut names: Vec<_> = listed.map(|own| own.name().to_owned()).collect();
        names.sort();
        t.check_equals(
            "the resources",
            vec!["inner", "outer"],
            names.iter().map(String::as_str).collect(),
        );
        Ok(())
    });
}

/// `GraphEditorView.onClose` — one that has something unsaved in it asks before it goes.
#[test]
fn closing_a_graph_asks_whether_to_save_it() {
    scenario("graph_close", |t| {
        let desk = Desk::new(&t.stage.tools, Folders::new(), "ldlib2");
        desk.open(t)?;
        let world = World::in_desk(t, &desk);
        let editor = desk.editor();
        let panel = world.panel(t, &desk)?;
        let open = |t: &mut TestContext| {
            t.check(
                "it opens",
                of::<ProviderPanel>(&panel).actions.open(&world.inner),
            );
            t.frames(5)?;
            Ok(views(editor).remove(0))
        };
        let saved = || world.saved(&world.inner).variables().count();
        for (button, is_closed, count) in [
            (".__cancel-button__", false, 0),
            (".__reject-button__", true, 0),
            (".__confirm-button__", true, 1),
        ] {
            let (id, view) = open(t)?;
            if !view.is_dirty() {
                add_input(&view, "x");
            }
            close(t, &desk, id)?;
            t.check_count(DIALOG, 1);
            t.click(button)?;
            t.frames(2)?;
            t.check_count(DIALOG, 0);
            t.check_equals(
                button,
                (is_closed, count),
                (views(editor).is_empty(), saved()),
            );
        }

        // One that cannot be saved stays, with what is in it.
        let (id, view) = open(t)?;
        add_input(&view, "y");
        fs::remove_file(world.file(&world.inner)).unwrap();
        close(t, &desk, id)?;
        t.click(".__confirm-button__")?;
        t.frames(2)?;
        t.check(
            "it is still there",
            views(editor).len() == 1 && view.is_dirty(),
        );
        t.check_count(DIALOG, 1);
        Ok(())
    });
}

/// `GraphView.onGraphViewDragPerform` — a graph is put into another by dragging it there, but not into itself, and
/// nothing else is taken for one.
#[test]
fn a_graph_is_dragged_into_another() {
    scenario("graph_drag", |t| {
        let desk = Desk::new(&t.stage.tools, Folders::new(), "ldlib2");
        desk.open(t)?;
        let world = World::in_desk(t, &desk);
        let panel = world.panel(t, &desk)?;
        let own = of::<ProviderPanel>(&panel);
        t.check("it opens", own.actions.open(&world.inner));
        t.frames(5)?;
        let (_, view) = views(desk.editor()).remove(0);
        let canvas = of::<GraphEditorView>(&view.element).canvas().unwrap();
        let cell = |t: &TestContext, name: &str| {
            let labels = panel.select(".__resource-cell_label__").into_iter();
            let mut labels = labels.filter(|label| t.stage.text(label) == name);
            labels.next().and_then(|label| label.parent()).unwrap()
        };
        let count = || with_canvas(&view, |_, graph| graph.nodes().count());
        let itself = cell(t, "inner");
        t.drag(&itself, &canvas)?;
        t.check_equals("not into itself", 0, count());
        let other = cell(t, "outer");
        t.drag(&other, &canvas)?;
        t.check_equals("another one", 1, count());
        let (name, shows) = with_canvas(&view, |_, graph| {
            let node = graph.nodes().next().unwrap();
            let shows = match &node.kind {
                ldlib2::nodegraph::NodeKind::Subgraph {
                    target: SubgraphTarget::External(path),
                    ..
                } => path.clone(),
                _ => String::new(),
            };
            (graph.title(node.uid).unwrap(), shows)
        });
        t.check_equals("called as its file", "outer".to_owned(), name);
        t.check_equals("by its path", world.outer.to_string(), shows);
        t.check("which leads there", view.is_dirty());

        t.check("the colours", desk.strip().select("color"));
        t.frames(3)?;
        let colors = desk.element.select(".__resource-cell_label__").into_iter();
        let mut colors = colors.filter(|label| t.stage.text(label) == "white");
        let color = colors.next().and_then(|label| label.parent()).unwrap();
        t.drag(&color, &canvas)?;
        t.check_equals("a colour is no graph", 1, count());
        Ok(())
    });
}

/// An editor with a graph open in it: put away and shown again it has the scale, the zoom and the resources it
/// had, and one that is made anew has them out of the files. The player's scale is theirs all the while.
#[test]
fn an_editor_with_a_graph_comes_back_as_it_was() {
    let test = Fixture::new();
    let desktop = &test.desktop;
    let files = test.folders.files();
    let set_up = |window: &UIElement| {
        let element = editor_of(window);
        let host = EditorResources::new(&test.kit);
        host.attach(&element);
        let world = World::new(&test.kit, &host, &files, Resources::default());
        let resource = world.library.open_path(&world.outer).unwrap();
        ldlib2::editor::resource::ResourceHost::open_view(&*host, &world.library.kind, resource);
        desktop.frames(6);
        (element, host, world)
    };
    let window = test.show();
    let (element, _host, world) = set_up(&window);
    let editor = of::<Editor>(&element);
    let view = views(editor).remove(0).1;
    let page = editor.appearance().unwrap();
    assert_eq!(
        (page.get().screen_scale, desktop.scale.get()),
        (FOLLOW_GAME, GAME_SCALE),
        "nothing was saved, and nothing is changed"
    );
    change(&page, |own| own.screen_scale = 1);
    editor.save_settings();
    with_canvas(&view, |view, _| view.viewport.set_scale(0.4));
    add_input(&view, "x");

    let own = of::<EditorWindow>(&window);
    assert!(own.minimize());
    assert_eq!(desktop.scale.get(), GAME_SCALE);
    assert_eq!(test.show(), window);
    desktop.frames(6);
    assert_eq!((desktop.scale.get(), zoom(&view)), (1, 0.4));
    assert!(view.is_dirty() && views(editor).len() == 1);
    assert!(of::<GraphEditorView>(&view.element).save());

    // Into a window of its own and back, and gone.
    assert!(own.pop_out() && desktop.scale.get() == GAME_SCALE);
    desktop.frames(6);
    assert_eq!((desktop.window().place.get().scale, zoom(&view)), (1, 0.4));
    assert!(own.dock_into_game() && desktop.scale.get() == 1);
    own.close_window();
    assert_eq!(desktop.scale.get(), GAME_SCALE);

    let window = test.show();
    let (element, _host, again) = set_up(&window);
    assert_eq!(desktop.scale.get(), 1);
    let view = views(of(&element)).remove(0).1;
    let read = with_canvas(&view, |_, graph| graph.to_value());
    assert_eq!(read, world.saved(&world.outer).to_value());
    assert_eq!(with_canvas(&view, |_, graph| graph.variables().count()), 1);
    assert_eq!(again.library.entries().len(), 2);
    of::<EditorWindow>(&window).close_window();
    assert_eq!(desktop.scale.get(), GAME_SCALE);
}
