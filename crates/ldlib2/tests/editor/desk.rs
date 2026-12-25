//! `test.TestEditor`, `test.TestProject` and `ContextMenus` — an editor that a scenario works in.
//!
//! Java's `TestEditor` is an `Editor` with one view more. What it is given here is what the crate leaves to
//! whoever has a game: an asset browser that is told which editor it is in, by way of an [`EditorResources`], and
//! the kinds of resources of a project. In Java the first is a parameter and the second a loop in `loadProject`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ldlib2::editor::browser::{AssetBrowser, AssetItem};
use ldlib2::editor::project::{Project, ProjectType};
use ldlib2::editor::resource::{Editing, Grid, ResourceKind, ResourceLibrary, Resources};
use ldlib2::editor::ui::dock::{CENTER, Place};
use ldlib2::editor::ui::history_view::HistoryView;
use ldlib2::editor::ui::resource_host::EditorResources;
use ldlib2::editor::ui::resource_view::ResourceView;
use ldlib2::editor::ui::shell::{Editor, EditorOptions, ProjectEvent};
use ldlib2::editor::ui::store::EditorStore;
use ldlib2::editor::ui::{View, ViewId};
use ldlib2::gui::ui::elements::Toolkit;
use ldlib2::gui::ui::elements::code::Language;
use ldlib2::gui::ui::elements::menu::Menu;
use ldlib2::gui::ui::elements::text::Text;
use ldlib2::gui::ui::elements::text_area::TextArea;
use ldlib2::gui::ui::style::values::{Length, Texture};
use ldlib2::gui::ui::util::{ITreeNode, MenuKey};
use ldlib2::gui::ui::widget::{Plain, UI, UIElement, Widget};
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
    pub host: Rc<EditorResources>,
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
        let host = EditorResources::new(kit);
        let told = host.as_host();
        let browser = AssetBrowser::new(kit, &told, &files, Resources::default(), Path::new(root));
        let browser = kit.element(browser);
        let options = EditorOptions {
            browser: Rc::new(browser.clone()),
            ..options
        };
        let element = kit.element(Editor::new(kit, options.clone()));
        host.attach(&element);
        // A view on a graph, as far as the panels and the browser care.
        let own = kit.clone();
        host.on_open("test_graph", move |resource| {
            let named = resource.clone();
            let title = move || Text::literal(named.title());
            Some(View {
                title: Some(Rc::new(title)),
                can_close: true,
                ..View::new("test_graph", Texture::default(), &own.element(Plain))
            })
        });

        let editor = of::<Editor>(&element);
        let code = kit.element(TextArea::code_editor(kit));
        of::<TextArea>(&code).set_language(Language::LSS);
        let view = View::new("Stylesheet Editor", Texture::default(), &code);
        editor.add_view(view, Place::new(CENTER));

        let resources: Rc<RefCell<Resources>> = Rc::default();
        let (kit, own) = (kit.clone(), Rc::clone(&files));
        let (loading, known) = (Rc::clone(&host), Rc::clone(&resources));
        editor.on_project(move |_, _, event| {
            // The editor takes them away by itself.
            known.take();
            if event == ProjectEvent::Opened {
                let resources = test_resources(&kit, &own);
                loading.load(&resources);
                known.replace(resources);
            }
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
