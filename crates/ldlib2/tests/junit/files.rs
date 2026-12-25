//! What the tests about files share: `@TempDir`, and a file dialog somebody can use.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use glam::Vec2;
use ldlib2::gui::ui::elements::Bindable;
use ldlib2::gui::ui::elements::Game;
use ldlib2::gui::ui::elements::dialog::Dialog;
use ldlib2::gui::ui::elements::file_dialog::{FileBrowser, FileRequest, file_dialog};
use ldlib2::gui::ui::elements::text_field::TextField;
use ldlib2::gui::ui::elements::tree_list::TreeList;
use ldlib2::gui::ui::util::{FileNode, ITreeNode};
use ldlib2::gui::ui::widget::{ModularUI, Plain, UI, UIElement, Widget};
use ldlib2::math::Size;
use ldlib2::uitest::Stage;
use ldlib2::utils::assets::{AssetFiles, AssetLayer, AssetMounts, PackAssets};
use uuid::Uuid;

/// `@TempDir` — a folder that is gone with its owner.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        let name = format!("ldlib2-junit-{}", Uuid::new_v4());
        Self(folder(std::env::temp_dir().join(name)))
    }

    /// What is at `path` in it, with `/` between the names.
    pub fn path(&self, path: &str) -> PathBuf {
        let names = path.split('/').filter(|name| !name.is_empty());
        names.fold(self.0.clone(), |folder, name| folder.join(name))
    }

    /// A game in this folder, over these layers.
    pub fn assets(&self, layers: Vec<AssetLayer>, suffixes: &[&str]) -> AssetFiles {
        let mut packs = PackAssets::new(layers);
        for suffix in suffixes {
            packs.register_suffix(suffix);
        }
        let mounts = AssetMounts::new(&self.0);
        AssetFiles { mounts, packs }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // It is in the folder for such things, and nobody misses it.
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `Files.createDirectories`.
pub fn folder(path: PathBuf) -> PathBuf {
    fs::create_dir_all(&path).unwrap();
    path
}

/// `Files.writeString`, with the folders around it.
pub fn write(file: &Path, text: &str) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

#[track_caller]
fn of<W: Widget>(element: &UIElement) -> &W {
    element.widget().expect("an element of another class")
}

/// A game that writes down which folders it was asked to show.
#[derive(Clone, Default)]
pub struct Desk {
    pub shown: Rc<RefCell<Vec<PathBuf>>>,
}

impl Game for Desk {
    fn open_folder(&self, folder: &Path) {
        self.shown.borrow_mut().push(folder.to_owned());
    }
}

impl Desk {
    /// Opens a dialog over an empty screen.
    pub fn open(&self, request: FileRequest) -> OpenDialog {
        let stage = Stage::new(self.clone());
        let root = stage.tools.element(Plain);
        root.layout().width(400.0).height(400.0);
        let ui = ModularUI::new(UI::new(root.clone(), Vec::new()), Instant::now());
        ui.init(Size::of(400, 400));
        let files = Rc::new(AssetFiles {
            mounts: AssetMounts::new(&request.roots[0]),
            packs: PackAssets::default(),
        });
        let dialog = file_dialog(&stage.tools, &files, "file", request, |_| {}).unwrap();
        assert!(of::<Dialog>(&dialog).show(&root));
        ui.settle();
        OpenDialog { ui, dialog }
    }
}

/// A file dialog that is shown.
pub struct OpenDialog {
    ui: ModularUI,
    dialog: UIElement,
}

impl OpenDialog {
    fn browser(&self) -> UIElement {
        let mut parts = self.dialog.flatten().into_iter();
        parts
            .find(|part| part.widget::<FileBrowser>().is_some())
            .unwrap()
    }

    /// What is picked in the tree.
    pub fn node(&self) -> Option<FileNode> {
        let browser = self.browser();
        let tree = &of::<FileBrowser>(&browser).tree;
        of::<TreeList<FileNode>>(tree).selected().pop()
    }

    /// The path of that.
    pub fn picked(&self) -> Option<PathBuf> {
        self.node().map(|node| node.key().clone())
    }

    /// What is in the field.
    pub fn text(&self) -> String {
        let browser = self.browser();
        of::<TextField>(&of::<FileBrowser>(&browser).field).raw_text()
    }

    pub fn type_in(&self, text: &str) {
        let browser = self.browser();
        let field = &of::<FileBrowser>(&browser).field;
        of::<TextField>(field).set_value(text.to_owned(), false);
    }

    /// Presses the button of that class.
    pub fn press(&self, class: &str) {
        let button = &self.dialog.select(class)[0];
        let at: Vec2 = button.position() + button.size() / 2.0;
        self.ui.mouse_moved(at);
        self.ui.mouse_pressed(at, 0);
        self.ui.mouse_released(at, 0, Instant::now());
        self.ui.settle();
    }

    /// How many dialogs there are. Another than this one is an error.
    pub fn count(&self) -> usize {
        let elements = self.ui.root().flatten().into_iter();
        elements
            .filter(|element| element.widget::<Dialog>().is_some())
            .count()
    }
}
