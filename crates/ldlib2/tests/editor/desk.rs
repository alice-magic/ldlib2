//! `test.TestEditor`, `test.TestProject` and `ContextMenus` — an editor that a scenario works in.
//!
//! Java's `TestEditor` is an `Editor` with one view more. What it is given here is what the crate leaves to
//! whoever has a game: the asset browser is told which editor it is in, and the kinds of resources of a
//! project get their tabs. In Java the first is a parameter and the second a loop in `loadProject`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ldlib2::configurator::core::{Configurator, EditAction};
use ldlib2::editor::browser::{AssetBrowser, AssetItem};
use ldlib2::editor::project::{Project, ProjectType};
use ldlib2::editor::resource::{
    Editing, Grid, OpenResource, ResourceHost, ResourceKind, ResourceLibrary, ResourcePanel,
    Resources,
};
use ldlib2::editor::ui::dock::{CENTER, Place};
use ldlib2::editor::ui::history_view::HistoryView;
use ldlib2::editor::ui::resource_view::{ResourceTab, ResourceView};
use ldlib2::editor::ui::shell::{Editor, EditorOptions, ProjectEvent};
use ldlib2::editor::ui::store::EditorStore;
use ldlib2::editor::ui::{View, ViewId};
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::elements::code::Language;
use ldlib2::gui::ui::elements::inspector::Inspector;
use ldlib2::gui::ui::elements::menu::Menu;
use ldlib2::gui::ui::elements::text_area::TextArea;
use ldlib2::gui::ui::style::values::{Length, Texture};
use ldlib2::gui::ui::util::{ITreeNode, MenuKey};
use ldlib2::gui::ui::widget::{UI, UIElement, WeakUIElement, Widget};
use ldlib2::uitest::{Failure, RunConfig, Scenario, TestContext, run};
use ldlib2::utils::assets::AssetFiles;
use ldlib2::utils::data::CompoundTag;

use crate::folders::Folders;

pub type Done = Result<(), Failure>;

/// Runs a scenario that must pass.
#[track_caller]
pub fn scenario(name: &str, body: impl Fn(&mut TestContext) -> Done + 'static) {
    let report = run(
        &RunConfig::default(),
        &[Scenario::new(name, "editor", body)],
    );
    assert!(report.is_pass(), "{}", report.summary());
}

/// What an element is.
#[track_caller]
pub fn of<W: Widget>(element: &UIElement) -> &W {
    element.widget().expect("it is another widget")
}

/// Checks what some things are called, in their order.
pub fn check_names(t: &mut TestContext, what: &str, expected: &[&str], actual: &[String]) {
    let actual: Vec<_> = actual.iter().map(String::as_str).collect();
    t.check_equals(what, expected.to_vec(), actual);
}

/// Waits for a thread, that has a clock of its own. A frame of the harness takes no time, so each of these is
/// given a millisecond.
pub fn wait_for_thread(
    t: &mut TestContext,
    what: &str,
    mut holds: impl FnMut(&TestContext) -> bool,
) -> Done {
    let timeout = std::mem::replace(&mut t.options.timeout_ms, 100_000);
    let done = t.wait_until(what, |t| {
        std::thread::sleep(std::time::Duration::from_millis(1));
        holds(t)
    });
    t.options.timeout_ms = timeout;
    done
}

// ---- the project ----

/// `TestProject`. Nothing is in it but its resources, which the [`Desk`] adds.
pub struct TestProject;

impl Project for TestProject {
    fn save(&self) -> CompoundTag {
        CompoundTag::new()
    }

    fn load(&mut self, _: &CompoundTag) {}
}

/// `TestProject.TYPE`.
pub struct TestProjectType;

impl ProjectType for TestProjectType {
    fn name(&self) -> &str {
        "project.test"
    }

    fn suffix(&self) -> &str {
        ".test.json"
    }

    fn create(&self) -> Box<dyn Project> {
        Box::new(TestProject)
    }
}

/// The resources of a `TestProject`. Those of Java's graph are of any kind that a view is opened for.
pub fn test_resources(kit: &Toolkit, files: &Rc<AssetFiles>) -> Resources {
    let mut resources = Resources::default();
    for kind in [
        ResourceKind::colors(),
        ResourceKind::textures(),
        ResourceKind::renderers(),
        ResourceKind::uis(kit),
        ResourceKind::new("test_graph", Texture::default(), Editing::View),
    ] {
        assert!(resources.add(&ResourceLibrary::new(kind, files)));
    }
    resources
}

// ---- the editor ----

/// What its editor does for the resources.
struct Host {
    kit: Toolkit,
    editor: RefCell<WeakUIElement>,
    /// `OPENED_VIEWS`.
    views: RefCell<Vec<(OpenResource, ViewId)>>,
}

impl Host {
    fn with<R: Default>(&self, run: impl FnOnce(&Editor) -> R) -> R {
        let editor = self.editor.borrow().upgrade();
        editor.map(|own| run(of(&own))).unwrap_or_default()
    }
}

impl ResourceHost for Host {
    fn push_history(&self, name: &str, action: EditAction) {
        self.with(|editor| of::<HistoryView>(&editor.history).push(name, action, None, true));
    }

    fn inspect(&self, row: Configurator) {
        let object = move |father: &mut ldlib2::configurator::core::ConfiguratorGroup| {
            father.add(row.clone());
        };
        self.with(|editor| {
            of::<Inspector>(&editor.inspector).inspect(Rc::new(object));
        });
    }

    fn open_view(&self, kind: &Rc<ResourceKind>, resource: OpenResource) {
        self.with(|editor| {
            let mut views = self.views.borrow_mut();
            let known = views.iter().find(|(own, _)| own.path() == resource.path());
            if let Some((_, view)) = known {
                editor.edit_dock(|dock| dock.select(*view));
                return;
            }
            let own = resource.clone();
            let title = move || ldlib2::gui::ui::elements::text::Text::literal(resource.title());
            let element = self.kit.element(ldlib2::gui::ui::widget::Plain);
            let view = View {
                title: Some(Rc::new(title)),
                can_close: true,
                ..View::new(&kind.name, kind.icon.clone(), &element)
            };
            let view = editor.add_view(view, Place::new(CENTER));
            editor.edit_dock(|dock| dock.select(view));
            views.push((own, view));
        });
    }
}

/// An editor over some files, and what it is made of.
pub struct Desk {
    pub files: Rc<AssetFiles>,
    pub options: EditorOptions,
    pub element: UIElement,
    pub browser: UIElement,
    /// The stylesheet a `TestEditor` is opened with.
    pub code: UIElement,
    /// The kinds of a project, once there is one.
    pub resources: Rc<RefCell<Resources>>,
    /// What its resources are told the editor is.
    pub host: Rc<dyn ResourceHost>,
    // Dropped last, for everything above may still look at it.
    pub folders: Rc<Folders>,
}

impl Desk {
    /// `new TestEditor()`, whose browser is of the folder `root` in the game.
    pub fn new(kit: &Toolkit, folders: Folders, root: &str) -> Self {
        let files = folders.files();
        Self::over(kit, folders, files, root)
    }

    pub fn over(kit: &Toolkit, folders: Folders, files: Rc<AssetFiles>, root: &str) -> Self {
        let store = EditorStore::new(folders.game(), &files);
        let options = EditorOptions {
            project_types: vec![Rc::new(TestProjectType)],
            ..EditorOptions::new("test", store)
        };
        Self::with(kit, Rc::new(folders), files, root, options)
    }

    pub fn with(
        kit: &Toolkit,
        folders: Rc<Folders>,
        files: Rc<AssetFiles>,
        root: &str,
        options: EditorOptions,
    ) -> Self {
        let host = Rc::new(Host {
            kit: kit.clone(),
            editor: RefCell::default(),
            views: RefCell::default(),
        });
        let told: Rc<dyn ResourceHost> = Rc::clone(&host) as _;
        let browser = AssetBrowser::new(kit, &told, &files, Resources::default(), Path::new(root));
        let browser = kit.element(browser);
        let options = EditorOptions {
            browser: Rc::new(browser.clone()),
            ..options
        };
        let element = kit.element(Editor::new(kit, options.clone()));
        host.editor.replace(element.downgrade());

        let editor = of::<Editor>(&element);
        let code = kit.element(TextArea::code_editor(kit));
        of::<TextArea>(&code).set_language(Language::LSS);
        let view = View::new("Stylesheet Editor", Texture::default(), &code);
        editor.add_view(view, Place::new(CENTER));

        let resources: Rc<RefCell<Resources>> = Rc::default();
        let (kit, own, shown) = (kit.clone(), Rc::clone(&files), browser.clone());
        let host = Rc::clone(&told);
        let known = Rc::clone(&resources);
        editor.on_project(move |editor, _, event| {
            let strip = of::<ResourceView>(&editor.resources);
            if event == ProjectEvent::Opened {
                let resources = test_resources(&kit, &own);
                strip.load(tabs(&kit, &told, &resources));
                known.replace(resources);
            } else {
                known.take();
                strip.clear();
            }
            of::<AssetBrowser>(&shown).set_resources(known.borrow().clone());
        });
        Self {
            files,
            options,
            element,
            browser,
            code,
            resources,
            host,
            folders,
        }
    }

    /// Shows it on the whole screen.
    pub fn open(&self, t: &mut TestContext) -> Done {
        let full = Length::Percent(100.0);
        self.element.layout().width(full).height(full);
        t.open("editor", UI::new(self.element.clone(), Vec::new()))?;
        t.wait_until("the editor has laid out", |_| self.element.size().x > 0.0)
    }

    pub fn editor(&self) -> &Editor {
        of(&self.element)
    }

    pub fn browser(&self) -> &AssetBrowser {
        of(&self.browser)
    }

    pub fn history(&self) -> &HistoryView {
        of(&self.editor().history)
    }

    pub fn strip(&self) -> &ResourceView {
        of(&self.editor().resources)
    }

    /// `editor.loadProject(new TestProject(), file)`.
    pub fn load_project(&self, file: Option<PathBuf>) {
        let kind = Rc::clone(&self.options.project_types[0]);
        self.editor().load_project(&kind, kind.new_project(), file);
    }

    pub fn library(&self, name: &str) -> Rc<ResourceLibrary> {
        Rc::clone(self.resources.borrow().get(name).expect("such a kind"))
    }

    /// The view of that name.
    #[track_caller]
    pub fn view(&self, name: &str) -> ViewId {
        let editor = self.editor();
        let is_it = |id: &ViewId| editor.view(*id).is_some_and(|view| view.name == name);
        editor
            .all_views()
            .into_iter()
            .find(is_it)
            .expect("such a view")
    }

    /// The cell of a file in the grid of the browser.
    pub fn cell(&self, file: &Path) -> Option<UIElement> {
        of::<Grid<AssetItem>>(&self.browser().grid).cell(&file.to_owned())
    }

    /// What the cells of the browser say, in their order.
    pub fn labels(&self) -> Vec<String> {
        let grid = of::<Grid<AssetItem>>(&self.browser().grid);
        let shown = self.browser().shown();
        shown
            .iter()
            .filter_map(|file| Some(grid.item(file)?.name))
            .collect()
    }
}

/// A tab for each kind, with the group it is in.
pub fn tabs(kit: &Toolkit, host: &Rc<dyn ResourceHost>, resources: &Resources) -> Vec<ResourceTab> {
    let tab = |library: &Rc<ResourceLibrary>| {
        let kind = &library.kind;
        let group = resources.group_of(&kind.name);
        ResourceTab {
            name: kind.name.clone(),
            icon: kind.icon.clone(),
            title: kind.name.clone(),
            group: group.map(|group| ldlib2::editor::ui::resource_view::ResourceGroup {
                id: group.id.clone(),
                title: group.name.clone(),
            }),
            content: kit.element(ResourcePanel::new(kit, host, library)),
        }
    };
    resources.iter().map(tab).collect()
}

// ---- menus ----

/// `ContextMenus.leaves` — the rows of the open menus whose translation key ends like that.
pub fn leaves(t: &TestContext, name: &str) -> Vec<UIElement> {
    let menus = t.ui().map(|ui| ui.select("menu")).unwrap_or_default();
    let rows = menus.iter().flat_map(|menu| of::<Menu>(menu).entries());
    let is_it = |key: &MenuKey| match key {
        MenuKey::Entry { name: own, .. } => own.ends_with(name),
        MenuKey::CrossLine => false,
    };
    rows.filter(|(node, _)| node.is_leaf() && is_it(node.key()))
        .map(|(_, row)| row)
        .collect()
}

/// Picks the entry of the open menu whose key ends like that.
pub fn pick(t: &mut TestContext, name: &str) -> Done {
    let found = leaves(t, name);
    t.require(&format!("the menu has one {name}"), found.len() == 1)?;
    t.click(&found[0])
}

/// How often something was called.
pub type Count = Rc<Cell<usize>>;
