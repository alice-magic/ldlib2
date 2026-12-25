//! `Editor`, as the resources and the asset browser in it ask for one.
//!
//! In Java both are handed the editor, and take its history, its inspector and its views from it. Here they
//! take a [`ResourceHost`], and this is the one that has an [`Editor`]. [`EditorResources`] is made before the
//! editor is, for the browser is part of that and wants it already:
//!
//! ```text
//! let host = EditorResources::new(&kit);
//! let browser = AssetBrowser::new(&kit, &host.as_host(), &files, Resources::default(), root);
//! let editor = kit.element(Editor::new(&kit, EditorOptions { browser: Rc::new(kit.element(browser)), .. }));
//! host.attach(&editor);
//! host.on_open("ui", move |resource| template_view(&tools, resource));
//! // … and when a project is opened:
//! host.load(&resources);
//! ```
//!
//! # Who opens what
//!
//! `setOnEdit` is a closure on the panel, and a kind that is edited in a view needs an editor to put that in.
//! What a [`ResourceKind`] says is that it [is one](crate::editor::resource::Editing::View), and what the view
//! is stands in a registry here, by the name of the kind. So the same resource opens the same way out of the
//! panel and out of the browser, and is open once.
//!
//! **Deviation.** `OPENED_VIEWS` is a static map for each kind, of the views in all editors, and is searched for
//! those of this one. It is a list of one editor's here. That a resource which is renamed takes its views along
//! is [`OpenResource`]'s to do.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use super::dock::{CENTER, Place};
use super::history_view::HistoryView;
use super::resource_view::{ResourceGroup, ResourceTab, ResourceView};
use super::shell::Editor;
use super::{View, ViewId};
use crate::configurator::core::{Configurator, ConfiguratorGroup, EditAction};
use crate::editor::project::ProjectType;
use crate::editor::resource::actions::show_over;
use crate::editor::resource::{
    OpenResource, ResourceHost, ResourceKind, ResourceLibrary, ResourcePanel, Resources,
};
use crate::gui::ui::elements::Toolkit;
use crate::gui::ui::elements::dialog::Dialog;
use crate::gui::ui::elements::inspector::Inspector;
use crate::gui::ui::widget::{UIElement, WeakUIElement};
use crate::registry::{LDLRegister, LDLRegistry};

/// The body of `setOnEdit` — a view on a resource, or `None` when that is broken.
pub type ViewMaker = Rc<dyn Fn(&OpenResource) -> Option<View>>;

/// An entry of `OPENED_VIEWS`.
struct Opened {
    kind: String,
    resource: OpenResource,
    view: ViewId,
}

/// An [`Editor`] for its resources, see [the module](self).
pub struct EditorResources {
    kit: Toolkit,
    editor: RefCell<WeakUIElement>,
    makers: RefCell<LDLRegistry<ViewMaker>>,
    opened: RefCell<Vec<Opened>>,
}

impl EditorResources {
    /// Without an editor yet. Until there is one it does nothing.
    pub fn new(kit: &Toolkit) -> Rc<Self> {
        Rc::new(Self {
            kit: kit.clone(),
            editor: RefCell::default(),
            makers: RefCell::new(LDLRegistry::new("ldlib2:resource_views")),
            opened: RefCell::default(),
        })
    }

    /// The same, as panels and browsers take it.
    pub fn as_host(self: &Rc<Self>) -> Rc<dyn ResourceHost> {
        Rc::clone(self) as _
    }

    /// The editor it is for from now on. It is not held.
    pub fn attach(&self, editor: &UIElement) {
        self.editor.replace(editor.downgrade());
    }

    fn with<R: Default>(&self, run: impl FnOnce(&Editor) -> R) -> R {
        let editor = self.editor.borrow().upgrade();
        let editor = editor.as_ref().and_then(UIElement::widget);
        editor.map(run).unwrap_or_default()
    }

    /// `setOnEdit` — has `make` open the resources of this kind, in place of whoever did.
    pub fn on_open(&self, kind: &str, make: impl Fn(&OpenResource) -> Option<View> + 'static) {
        let make: ViewMaker = Rc::new(make);
        // It could only fail if it was frozen, and nobody can do that.
        let _ = self
            .makers
            .borrow_mut()
            .replace(LDLRegister::new(kind), make);
    }

    /// `resourceView.loadResources(project.getResources())` — a tab for each kind with its panel in it, and the
    /// browser knows them too. They go when the project is closed.
    pub fn load(self: &Rc<Self>, resources: &Resources) {
        let host = self.as_host();
        let tab = |library: &Rc<ResourceLibrary>| {
            let kind = &library.kind;
            let group = resources.group_of(&kind.name);
            ResourceTab {
                name: kind.name.clone(),
                icon: kind.icon.clone(),
                title: kind.name.clone(),
                group: group.map(|group| ResourceGroup {
                    id: group.id.clone(),
                    title: group.name.clone(),
                }),
                content: self
                    .kit
                    .element(ResourcePanel::new(&self.kit, &host, library)),
            }
        };
        self.with(|editor| {
            if let Some(view) = editor.resources.widget::<ResourceView>() {
                view.load(resources.iter().map(tab));
                view.browser().set_resources(resources);
            }
        });
    }

    /// `selectOpenedView` — the view this resource is open in, if it is.
    pub fn view_of(&self, kind: &str, resource: &OpenResource) -> Option<ViewId> {
        let path = resource.path();
        let opened = self.opened.borrow();
        let mut opened = opened.iter();
        let is_it = |own: &&Opened| own.kind == kind && own.resource.path() == path;
        opened.find(is_it).map(|own| own.view)
    }
}

impl ResourceHost for EditorResources {
    fn push_history(&self, name: &str, action: EditAction) {
        let editor = self.editor.borrow().upgrade();
        let editor = editor.as_ref().and_then(UIElement::widget::<Editor>);
        let history = editor.and_then(|editor| editor.history.widget::<HistoryView>());
        match history {
            Some(history) => history.push(name, action, None, true),
            None => ().push_history(name, action),
        }
    }

    fn inspect(&self, row: Configurator) {
        self.with(|editor| {
            if let Some(inspector) = editor.inspector.widget::<Inspector>() {
                inspector.inspect(Rc::new(move |father: &mut ConfiguratorGroup| {
                    father.add(row.clone());
                }));
            }
        });
    }

    fn open_view(&self, kind: &Rc<ResourceKind>, resource: OpenResource) {
        self.with(|editor| {
            let is_open = |own: &Opened| editor.view(own.view).is_some();
            self.opened.borrow_mut().retain(is_open);
            if let Some(view) = self.view_of(&kind.name, &resource) {
                editor.bring_to_front(view);
                return;
            }
            let make = self.makers.borrow().get(&kind.name).cloned();
            let Some(make) = make else {
                return;
            };
            let Some(view) = make(&resource) else {
                let notice = Dialog::notice(&self.kit, "editor.error", "editor.loading_failed");
                show_over(&self.editor.borrow(), &notice);
                return;
            };
            let view = editor.add_view(view, Place::new(CENTER));
            editor.bring_to_front(view);
            self.opened.borrow_mut().push(Opened {
                kind: kind.name.clone(),
                resource,
                view,
            });
        });
    }

    fn project_type(&self, file: &Path) -> Option<Rc<dyn ProjectType>> {
        self.with(|editor| editor.project_type_of(file))
    }

    fn open_project(&self, file: &Path) -> bool {
        self.with(|editor| editor.open_project(file))
    }

    fn open_file(&self, file: &Path) {
        self.kit.game.open_folder(file);
    }
}
