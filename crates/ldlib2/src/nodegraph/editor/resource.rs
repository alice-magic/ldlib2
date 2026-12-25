//! `GraphResource` and `GraphResourceProviderContainer` — graphs among the resources of an editor.
//!
//! # What the container was
//!
//! A panel for a kind of resource, with four closures changed: what a new one is, what is dragged, that one can
//! also be opened that cannot be written, and how it is opened. That is a
//! [`ResourceKind`], and [`resource_kind`] makes the one for a graph. What is left is what those closures need, and
//! none of it is a panel's:
//!
//! - which kinds of graphs there are, for one may show another: [`GraphLibrary`], by their names;
//! - reading the graph another one refers to: [`GraphLibrary::resolver`];
//! - opening one to be edited and writing it back to the library it is from: [`GraphLibrary::open`];
//! - a view on it: [`GraphLibrary::view`].
//!
//! ```text
//! let graphs = GraphLibrary::new(&kit, registry, preferences);
//! resources.add(&graphs.add(Rc::new(Materials), &files)?);
//! graphs.install(&host);      // an `EditorResources`
//! host.load(&resources);
//! ```
//!
//! # Paths
//!
//! What a graph has for another is the text of a [`ResourcePath`]: `file(./ldlib2/assets/…)`. That is also what is
//! [dragged](DraggingGraph) and what the [registry](super::registry) is told.
//!
//! `saveRouted` looks for the library a path is in, for the resolver it is called from is that of another. Here a
//! graph that is open [knows its own](crate::editor::resource::OpenResource), also after it was renamed.
//!
//! # What is remembered
//!
//! A resolver is asked for a graph whenever a node that shows it is defined. It is read once, and again when the
//! resource is another value than it was, or one of those that were looked up for its own nodes is. In Java it is
//! read every time.
//!
//! **Deviations.** A graph of another kind resolves its own subgraphs, too. Java gives it no resolver. A graph that
//! shows itself, on whatever way, shows its last known ports there. In Java it is read until the stack is full.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::registry::SubgraphRegistry;
use super::view::{GraphEditorView, GraphOrigin, GraphTools};
use crate::editor::resource::kind::NEW_NAME;
use crate::editor::resource::{
    Editing, OpenResource, Preset, ResourceKind, ResourceLibrary, ResourcePath,
};
use crate::editor::ui::resource_host::EditorResources;
use crate::editor::ui::{Unsaved, View};
use crate::gui::ui::elements::Toolkit;
use crate::gui::ui::elements::skin::icon;
use crate::gui::ui::elements::text::Text;
use crate::gui::ui::style::values::Texture;
use crate::gui::ui::widget::UIElement;
use crate::nodegraph::graph::{Graph, GraphModel, GraphResolver};
use crate::nodegraph::gui::PreferenceStore;
use crate::registry::{LDLRegister, LDLRegistry, RegistryError};
use crate::syncdata::PersistedSerializable;
use crate::utils::assets::AssetFiles;

/// `GraphResource` — a kind of resource that is a graph.
///
/// [`write`](Self::write) and [`read`](Self::read) are a pair. One that keeps something beside the graph, such as
/// settings, overrides both, and everything that opens or resolves such a graph goes through them.
pub trait GraphResource {
    /// `getName`, which its files end with and nothing else among the resources is called.
    fn name(&self) -> &str;

    /// What kind of graph it is.
    fn graph(&self) -> Rc<dyn Graph>;

    /// `getIcon`.
    fn icon(&self) -> Texture {
        icon("graph")
    }

    /// `createGraph` — a new one.
    fn create(&self) -> GraphModel {
        GraphModel::new(self.graph())
    }

    /// `serializeGraphResource` — an object, for nothing else is taken for a graph.
    fn write(&self, graph: &GraphModel) -> Value {
        graph.to_value()
    }

    /// `deserializeGraphResource`. `None` when it is none. What it refers to it finds with `resolver`, and has to
    /// have that before it is loaded.
    fn read(&self, saved: &Value, resolver: Option<GraphResolver>) -> Option<GraphModel> {
        let mut graph = self.create();
        graph.set_resolver(resolver);
        saved.is_object().then(|| graph.load_value(saved))?;
        Some(graph)
    }

    /// `getGraphViewFactory` — what is around a [`GraphCanvas`](crate::nodegraph::gui::GraphCanvas) in an editor for
    /// these, and in the graphs one goes into from there. At first nothing.
    fn frame(&self, _kit: &Toolkit, canvas: &UIElement) -> UIElement {
        canvas.clone()
    }
}

/// `GraphResourceProviderContainer.DraggingGraph` — what is dragged out of the resources. Its serde form is what a
/// drag has. Which kind it is, the one it is dropped on finds out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraggingGraph {
    /// `path`.
    #[serde(rename = "ldlib2:graph")]
    pub path: String,
}

/// `createResourceProviderContainer` — the kind for the panels.
pub fn resource_kind(resource: &Rc<dyn GraphResource>) -> ResourceKind {
    let made = Rc::clone(resource);
    let preset = Preset {
        icon: resource.icon(),
        name: resource.name().to_owned(),
        file_name: NEW_NAME.to_owned(),
        make: Rc::new(move || made.write(&made.create())),
    };
    ResourceKind {
        read: Rc::new(|value| value.is_object().then(|| value.clone())),
        presets: vec![preset],
        payload: Rc::new(|path, _| {
            json!(DraggingGraph {
                path: path.to_string()
            })
        }),
        // Which can be opened whoever has it: what is built in is there to be looked at.
        ..ResourceKind::new(resource.name(), resource.icon(), Editing::View)
    }
}

/// A kind of graph, and where those are.
#[derive(Clone)]
struct Shelf {
    resource: Rc<dyn GraphResource>,
    library: Rc<ResourceLibrary>,
}

/// The kind of graph that asks for another, and the path it has for that.
type Key = (String, String);
/// What was looked up, and what was there.
type Need = (Key, Option<Rc<Value>>);

/// A graph that was read for others to show.
struct Loaded {
    /// All it took, itself included. It is as good as new while nothing of that is another.
    needs: Vec<Need>,
    graph: Option<Rc<GraphModel>>,
}

/// All graphs there are among the resources of an editor. See [the module](self).
pub struct GraphLibrary {
    kit: Toolkit,
    /// Who is told when one is saved.
    pub registry: SubgraphRegistry,
    preferences: Rc<RefCell<PreferenceStore>>,
    shelves: RefCell<LDLRegistry<Shelf>>,
    loaded: RefCell<HashMap<Key, Loaded>>,
    /// Those that are being read, each with what it took so far. One may be on the way to itself.
    loading: RefCell<Vec<(Key, Vec<Need>)>>,
}

impl GraphLibrary {
    /// Without any kind yet. All editors should have the same registry.
    pub fn new(
        kit: &Toolkit,
        registry: SubgraphRegistry,
        preferences: &Rc<RefCell<PreferenceStore>>,
    ) -> Rc<Self> {
        Rc::new(Self {
            kit: kit.clone(),
            registry,
            preferences: Rc::clone(preferences),
            shelves: RefCell::new(LDLRegistry::new("ldlib2:graph_resources")),
            loaded: RefCell::default(),
            loading: RefCell::default(),
        })
    }

    /// Adds a kind, and has its resources listed. What is returned is for the
    /// [`Resources`](crate::editor::resource::Resources) of a project.
    ///
    /// # Errors
    ///
    /// When there is one of that name.
    pub fn add(
        &self,
        resource: Rc<dyn GraphResource>,
        files: &Rc<AssetFiles>,
    ) -> Result<Rc<ResourceLibrary>, RegistryError> {
        let register = LDLRegister::new(resource.name());
        let library = ResourceLibrary::new(resource_kind(&resource), files);
        let shelf = Shelf {
            resource,
            library: Rc::clone(&library),
        };
        self.shelves.borrow_mut().register(register, shelf)?;
        Ok(library)
    }

    /// Has an editor open graphs in a [`GraphEditorView`].
    pub fn install(self: &Rc<Self>, host: &EditorResources) {
        for name in self.shelves.borrow().names() {
            let own = Rc::clone(self);
            host.on_open(name, move |resource| own.view(resource));
        }
    }

    /// The kind that has something at `path`, `first` before any other, and what that is.
    fn find(&self, first: &str, path: &ResourcePath) -> Option<(Shelf, Rc<Value>)> {
        let shelves = self.shelves.borrow();
        let others = shelves.iter().filter(|(own, _)| own.name != first);
        let own = shelves.get(first).into_iter();
        let mut all = own.chain(others.map(|(_, shelf)| shelf));
        all.find_map(|shelf| Some((shelf.clone(), shelf.library.get(path)?)))
    }

    /// `createReferenceResolver` — what the graphs of the kind `of` find others with. It does not keep the library.
    pub fn resolver(self: &Rc<Self>, of: &str) -> GraphResolver {
        let (own, of) = (Rc::downgrade(self), of.to_owned());
        Rc::new(move |path| own.upgrade()?.resolve(&of, path))
    }

    fn resolve(self: &Rc<Self>, of: &str, path: &str) -> Option<Rc<GraphModel>> {
        let key = (of.to_owned(), path.to_owned());
        let found = self.look_up(&key);
        let value = found.as_ref().map(|(_, value)| Rc::clone(value));
        self.note(&(key.clone(), value));
        let (shelf, value) = found?;
        if self.loading.borrow().iter().any(|(own, _)| *own == key) {
            return None;
        }
        if let Some(known) = self.loaded.borrow().get(&key)
            && known.needs.iter().all(|need| self.is_still_so(need))
        {
            known.needs.iter().for_each(|need| self.note(need));
            return known.graph.clone();
        }
        let first = (key.clone(), Some(Rc::clone(&value)));
        self.loading.borrow_mut().push((key.clone(), vec![first]));
        let resolver = self.resolver(shelf.resource.name());
        let graph = shelf.resource.read(&value, Some(resolver)).map(Rc::new);
        let read = self.loading.borrow_mut().pop();
        let needs = read.map(|(_, needs)| needs).unwrap_or_default();
        needs.iter().for_each(|need| self.note(need));
        let known = Loaded {
            needs,
            graph: graph.clone(),
        };
        self.loaded.borrow_mut().insert(key, known);
        graph
    }

    fn look_up(&self, (of, path): &Key) -> Option<(Shelf, Rc<Value>)> {
        self.find(of, &ResourcePath::parse(path)?)
    }

    /// Whatever is being read took this.
    fn note(&self, need: &Need) {
        if let Some((_, needs)) = self.loading.borrow_mut().last_mut()
            && !needs.iter().any(|(key, _)| *key == need.0)
        {
            needs.push(need.clone());
        }
    }

    fn is_still_so(&self, (key, before): &Need) -> bool {
        match (self.look_up(key), before) {
            (Some((_, now)), Some(before)) => Rc::ptr_eq(&now, before),
            (now, before) => now.is_none() && before.is_none(),
        }
    }

    /// `resolveForeign` and `saveRouted` — the graph at `path`, to be edited. It is looked for among those of the
    /// kind `of` first, and then among all others.
    pub fn open(self: &Rc<Self>, of: &str, path: &str) -> Option<Rc<dyn GraphOrigin>> {
        let path = ResourcePath::parse(path)?;
        let (shelf, _) = self.find(of, &path)?;
        let file = shelf.library.open_path(&path)?;
        Some(self.origin(&shelf, file))
    }

    fn origin(self: &Rc<Self>, shelf: &Shelf, file: OpenResource) -> Rc<dyn GraphOrigin> {
        Rc::new(GraphFile {
            graphs: Rc::clone(self),
            resource: Rc::clone(&shelf.resource),
            file,
        })
    }

    /// `openGraphForEdit` — a view on a graph among the resources. `None` when it is of no kind there is, was
    /// removed, or is broken.
    pub fn view(self: &Rc<Self>, resource: &OpenResource) -> Option<View> {
        let kind = Rc::clone(resource.entry().provider.kind());
        let shelf = self.shelves.borrow().get(&kind.name)?.clone();
        let (graphs, of) = (Rc::clone(self), kind.name.clone());
        let (framed, kit) = (Rc::clone(&shelf.resource), self.kit.clone());
        let tools = GraphTools {
            kit: self.kit.clone(),
            registry: self.registry.clone(),
            preferences: Rc::clone(&self.preferences),
            find: Rc::new(move |path| graphs.open(&of, path)),
            frame: Rc::new(move |canvas| framed.frame(&kit, canvas)),
        };
        let element = self.kit.element(GraphEditorView::new(&tools));
        let origin = self.origin(&shelf, resource.clone());
        element
            .widget::<GraphEditorView>()?
            .load(origin)
            .then_some(())?;

        // The element has the view, and nothing the view has may have the element.
        let asked = element.downgrade();
        let ask = move |question: fn(&GraphEditorView) -> bool| {
            let element = asked.upgrade();
            let view = element.as_ref().and_then(UIElement::widget);
            view.is_some_and(question)
        };
        let (marked, dirty, saved, named) = (ask.clone(), ask.clone(), ask, resource.clone());
        let title = move || {
            let is_dirty = marked(GraphEditorView::shows_dirty);
            let mark = if is_dirty { " *" } else { "" };
            Text::literal(format!("{}{mark}", named.title()))
        };
        Some(View {
            title: Some(Rc::new(title)),
            can_close: true,
            unsaved: Some(Unsaved {
                is_dirty: Rc::new(move || dirty(GraphEditorView::is_dirty)),
                save: Rc::new(move || saved(GraphEditorView::save_or_say)),
            }),
            ..View::new("editor.view.graph_editor", shelf.resource.icon(), &element)
        })
    }
}

/// A graph among the resources.
struct GraphFile {
    graphs: Rc<GraphLibrary>,
    resource: Rc<dyn GraphResource>,
    file: OpenResource,
}

impl GraphOrigin for GraphFile {
    fn path(&self) -> Option<String> {
        Some(self.file.path().to_string())
    }

    fn is_writable(&self) -> bool {
        self.file.is_writable()
    }

    fn load(&self) -> Option<GraphModel> {
        let resolver = self.graphs.resolver(self.resource.name());
        self.resource.read(&*self.file.value()?, Some(resolver))
    }

    fn value(&self, graph: &GraphModel) -> Value {
        self.resource.write(graph)
    }

    fn save(&self, graph: &GraphModel) -> bool {
        self.file.save(self.value(graph)).is_ok()
    }
}
