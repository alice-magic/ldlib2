//! Folders with resources in them, and an editor around those, for the tests of this package and the asset
//! browser.

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use serde_json::{Value, json};

use super::*;
use crate::configurator::core::{Configurator, EditAction};
use crate::editor::project::ProjectType;
use crate::gui::ui::elements::fixture::of;
use crate::gui::ui::widget::ModularUI;
use crate::utils::assets::{AssetFiles, AssetLayer, AssetMounts, PackAssets};
use crate::utils::scope::Scope;

/// A folder of a test's own, which is the game's, and gone at the end of it.
pub struct Folders {
    dir: PathBuf,
    pub files: Rc<AssetFiles>,
    suffixes: Vec<String>,
    _scope: Scope<'static>,
}

impl Folders {
    pub fn new(test: &str) -> Self {
        Self::with_pack(test, &[])
    }

    /// With a resource pack in `pack`, that has kinds of these names in it. See [`Self::packed`].
    pub fn with_pack(test: &str, kinds: &[&str]) -> Self {
        let dir = format!("ldlib2-resources-{}-{test}", std::process::id());
        let dir = std::env::temp_dir().join(dir);
        fs::create_dir_all(&dir).unwrap();
        let remove = dir.clone();
        let scope = Scope::new(move || {
            let _ = fs::remove_dir_all(remove);
        });
        let files = AssetFiles {
            mounts: AssetMounts::new(&dir),
            packs: PackAssets::default(),
        };
        Self {
            dir,
            files: Rc::new(files),
            suffixes: kinds.iter().map(|kind| format!(".{kind}.json")).collect(),
            _scope: scope,
        }
    }

    pub fn path(&self, path: &str) -> PathBuf {
        let names = path.split('/').filter(|name| !name.is_empty());
        names.fold(self.dir.clone(), |dir, name| dir.join(name))
    }

    pub fn write(&self, path: &str, text: &str) {
        let file = self.path(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    pub fn resource(&self, path: &str, kind: &str, data: Value) {
        self.write(path, &json!({ "type": kind, "data": data }).to_string());
    }

    /// The files of a game that is in one of the folders.
    pub fn files_in(&self, game: &str) -> Rc<AssetFiles> {
        Rc::new(AssetFiles {
            mounts: AssetMounts::new(&self.path(game)),
            packs: PackAssets::default(),
        })
    }

    /// With what is in `pack` as of now below them.
    pub fn packed(&self) -> Rc<AssetFiles> {
        let mut packs = PackAssets::new([AssetLayer {
            root: self.path("pack"),
            source: "the pack".to_owned(),
        }]);
        for suffix in &self.suffixes {
            packs.register_suffix(suffix);
        }
        Rc::new(AssetFiles {
            mounts: AssetMounts::new(&self.dir),
            packs,
        })
    }

    /// The colours in a folder.
    pub fn provider(&self, folder: &str) -> Rc<Provider> {
        let kind = Rc::new(ResourceKind::colors());
        Provider::folder(&kind, &self.files, Path::new(folder))
    }
}

/// An editor that keeps what it is told.
#[derive(Default)]
pub struct Desk {
    done: RefCell<Vec<EditAction>>,
    /// How many of those are not undone.
    at: Cell<usize>,
    pub rows: RefCell<Vec<Configurator>>,
    pub views: RefCell<Vec<OpenResource>>,
    pub opened: RefCell<Vec<PathBuf>>,
    pub projects: RefCell<Vec<PathBuf>>,
    pub project_type: RefCell<Option<Rc<dyn ProjectType>>>,
}

impl Desk {
    pub fn len(&self) -> usize {
        self.at.get()
    }

    pub fn undo(&self) {
        let at = self.at.get() - 1;
        let action = self.done.borrow()[at].clone();
        action.undo();
        self.at.set(at);
    }

    pub fn redo(&self) {
        let action = self.done.borrow()[self.at.get()].clone();
        action.execute();
        self.at.set(self.at.get() + 1);
    }
}

impl ResourceHost for Desk {
    fn push_history(&self, _: &str, action: EditAction) {
        action.execute();
        self.done.borrow_mut().truncate(self.at.get());
        self.done.borrow_mut().push(action);
        self.at.set(self.at.get() + 1);
    }

    fn inspect(&self, row: Configurator) {
        self.rows.borrow_mut().push(row);
    }

    fn open_view(&self, _: &Rc<ResourceKind>, resource: OpenResource) {
        self.views.borrow_mut().push(resource);
    }

    fn project_type(&self, file: &Path) -> Option<Rc<dyn ProjectType>> {
        let own = self.project_type.borrow();
        let own = own.as_ref()?;
        file.to_str()?
            .ends_with(own.suffix())
            .then(|| Rc::clone(own))
    }

    fn open_project(&self, file: &Path) -> bool {
        let is_one = self.project_type(file).is_some();
        if is_one {
            self.projects.borrow_mut().push(file.to_owned());
        }
        is_one
    }

    fn open_file(&self, file: &Path) {
        self.opened.borrow_mut().push(file.to_owned());
    }
}

/// The dialogs that are open, the last opened last.
pub fn dialogs(ui: &ModularUI) -> Vec<UIElement> {
    ui.root().select("dialog")
}

/// Presses a button on the middle of an element and lets go.
pub fn press(ui: &ModularUI, element: &UIElement, button: i32) {
    ui.settle();
    let at = element.position() + element.size() / 2.0;
    ui.mouse_moved(at);
    ui.mouse_pressed(at, button);
    ui.mouse_released(at, button, Instant::now());
    ui.settle();
}

/// Confirms the last dialog, with `text` written into its field if there is any.
#[track_caller]
pub fn answer(ui: &ModularUI, text: Option<&str>) {
    ui.settle();
    let dialog = dialogs(ui).pop().expect("a dialog");
    if let Some(text) = text {
        let field = dialog.select("text-field").remove(0);
        // As if it was typed, less what cannot be.
        of::<TextField>(&field).select(0, usize::MAX).insert(text);
    }
    let confirm = dialog.select(".__confirm-button__").remove(0);
    press(ui, &confirm, 0);
}

/// Opens every branch of a menu and says what is in it: `a, b[c, d], -`.
pub fn entries(menu: MenuBuilder) -> String {
    fn list(node: &crate::gui::ui::util::MenuNode) -> String {
        let children = node.children();
        let shown = children.iter().map(|child| {
            let name = match child.key() {
                MenuKey::CrossLine => "-",
                MenuKey::Entry { name, .. } => name.rsplit('.').next().unwrap(),
            };
            if child.is_leaf() {
                name.to_owned()
            } else {
                format!("{name}[{}]", list(child))
            }
        });
        shown.collect::<Vec<_>>().join(", ")
    }
    use crate::gui::ui::util::{ITreeNode, MenuKey};
    list(&menu.build())
}

/// Runs the entry of a menu whose name ends in `name`, in a branch or not.
#[track_caller]
pub fn choose(menu: MenuBuilder, name: &str) {
    use crate::gui::ui::util::{ITreeNode, MenuKey};
    let all = menu.build().flatten();
    let entry = all.iter().find(|node| match node.key() {
        MenuKey::Entry { name: own, .. } => node.is_leaf() && own.ends_with(name),
        MenuKey::CrossLine => false,
    });
    assert!(MenuBuilder::handle(entry.expect("such an entry")), "{name}");
}
