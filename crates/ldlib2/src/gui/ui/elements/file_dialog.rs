//! `Dialog.showFileDialog`, `FileDialogActions` and `FileDialogDefaults` — picking a file or a folder, or a
//! place for a new one.
//!
//! This crate has a file system: [`AssetFiles`] says what a folder holds, the packs' files included, and
//! [`FileNode`] is a tree of that. So all of it is here. What takes the system is two windows of its own,
//! [`Game::open_folder`](super::Game::open_folder) and [`Game::pick_folder`](super::Game::pick_folder).
//!
//! The 200 lines of closures over each other's variables are a widget, [`FileBrowser`], which is what
//! [`file_dialog`] puts into a [`Dialog`]. The nine arguments are a [`FileRequest`].
//!
//! Nothing refreshes the tree after a folder was made or renamed. A [`TreeList`] follows its nodes, and
//! those follow the disk, whoever changes it.
//!
//! # Deviations
//!
//! - Without a folder to show there is no dialog. Java returns one with nothing in it.
//! - A name for a new file goes into the first folder when nothing is picked in the tree. In Java the
//!   dialog closes, and nothing else happens.
//! - Quotes around a path are taken off when it is confirmed, too, and not only by the buttons.
//! - Letters that differ only in case are the same in a path on Windows, for the disk says so.
//! - Through a link that leads out of the folders nothing is made, renamed or deleted, as nothing is picked
//!   there. The link itself can go. In Java the menu does it, and only picking is refused.
//! - A folder of the dialog cannot be deleted from another one that it is in.
//! - A new file has a name that a file can have. Java hands on what is typed.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::Vec2;
use taffy::FlexDirection;

use super::super::style::values::Length;
use super::super::util::{FileFilter, FileNode, ITreeNode, MenuBuilder};
use super::super::widget::{EventKind, UIElement, Widget};
use super::controls::Button;
use super::dialog::Dialog;
use super::menu::Menu;
use super::scroll::ScrollerView;
use super::skin::icon;
use super::text::Text;
use super::text_field::TextField;
use super::tree_list::{TreeList, TreeOptions};
use super::{Bindable, Own, Plain, Toolkit, method, set_displayed};
use crate::gui::texture::FileIcons;
use crate::utils::assets::AssetFiles;

const FULL: Length = Length::Percent(100.0);

const NOT_FOUND: &str = "editor.file_not_found";
const OUTSIDE: &str = "ldlib.gui.file_dialog.outside_root";
const FAILED: &str = "ldlib.gui.file_dialog.failed";
const NAME_EXISTS: &str = "ldlib.gui.file_dialog.name_exists";
const INVALID_NAME: &str = "ldlib.gui.file_dialog.invalid_name";

/// `Dialog.FileFeature` — what the dialog lets the user do besides picking. All of it by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileFeatures {
    /// `OPEN_FOLDER` — the buttons that go to a typed path, show it in the system's window, and pick a
    /// folder there.
    pub open_folder: bool,
    /// `NEW_FOLDER`, in the menu of the right button.
    pub new_folder: bool,
    /// `RENAME`.
    pub rename: bool,
    /// `DELETE`, after asking.
    pub delete: bool,
}

impl FileFeatures {
    /// `NONE` — only picking.
    pub const NONE: Self = Self {
        open_folder: false,
        new_folder: false,
        rename: false,
        delete: false,
    };
}

impl Default for FileFeatures {
    fn default() -> Self {
        Self {
            open_folder: true,
            new_folder: true,
            rename: true,
            delete: true,
        }
    }
}

/// The arguments of `showFileDialog`.
#[derive(Clone)]
pub struct FileRequest {
    /// `roots` — the folders to show, side by side if there are several. They are made if they are not
    /// there, and one that cannot be is left out. What is picked is in one of them.
    pub roots: Vec<PathBuf>,
    /// `rootName` — what the row of each says, when there are several.
    pub root_name: Rc<dyn Fn(&Path) -> String>,
    /// `isSelector` — picks something that is there. Otherwise it is a place for something new.
    pub picks_existing: bool,
    /// `defaultValue` — what is picked at first.
    pub initial: Option<PathBuf>,
    /// `valid` — which files are shown.
    pub filter: Option<FileFilter>,
    /// `features`.
    pub features: FileFeatures,
}

impl FileRequest {
    /// For something in `folder`.
    pub fn new(folder: impl Into<PathBuf>, picks_existing: bool) -> Self {
        Self {
            roots: vec![folder.into()],
            root_name: Rc::new(name_of),
            picks_existing,
            initial: None,
            filter: None,
            features: FileFeatures::default(),
        }
    }
}

/// `File.getName`.
pub(crate) fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// `Dialog.suffixFilter` — folders, and files whose name ends in one of these, whatever its case.
pub fn suffix_filter(suffixes: &[&str]) -> FileFilter {
    let suffixes: Vec<_> = suffixes
        .iter()
        .map(|suffix| suffix.to_lowercase())
        .collect();
    Rc::new(move |node| {
        let name = node.name().to_lowercase();
        !node.is_file() || suffixes.iter().any(|suffix| name.ends_with(suffix))
    })
}

/// `Dialog.showFileDialog` — a dialog that asks for a file, and calls `result` with it. To be
/// [shown](Dialog::show). `None` when the first of the folders is not there and cannot be made.
pub fn file_dialog(
    kit: &Toolkit,
    files: &Rc<AssetFiles>,
    title: &str,
    request: FileRequest,
    result: impl Fn(&Path) + 'static,
) -> Option<UIElement> {
    let browser = kit.element(FileBrowser::new(kit, files, title, request, result)?);
    let element = kit.element(Dialog::new(kit));
    let dialog = element.widget::<Dialog>()?;
    dialog.set_auto_close(false).set_title(title);
    let layout = dialog.overlay.layout();
    layout.width(240.0).max_width(Length::Percent(95.0));
    dialog.content.add_child(&browser);
    let confirmed = browser.downgrade();
    dialog.add_button("ldlib.gui.tips.confirm", "__confirm-button__", move || {
        let browser = confirmed.upgrade();
        if let Some(browser) = browser.as_ref().and_then(UIElement::widget::<FileBrowser>) {
            browser.confirm();
        }
    });
    dialog.add_cancel();
    Some(element)
}

/// What is in the dialog: a field for a path, some buttons, and the tree.
pub struct FileBrowser {
    kit: Toolkit,
    own: Own,
    /// `textField`, a [`TextField`]. Of something that is there it says the path, and of something new the
    /// name.
    pub field: UIElement,
    /// The row of buttons for [`FileFeatures::open_folder`].
    pub tools: UIElement,
    /// `treeList`, a [`TreeList`] of [`FileNode`]s.
    pub tree: UIElement,
    /// `scrollerView`, a [`ScrollerView`].
    pub scroller: UIElement,
    title: String,
    files: Rc<AssetFiles>,
    /// `shown` — the folders that are there. Never empty.
    folders: Vec<PathBuf>,
    root: FileNode,
    picks_existing: bool,
    features: FileFeatures,
    result: Rc<dyn Fn(&Path)>,
    /// `pickingFolder` — the system's window is open.
    is_picking: Cell<bool>,
}

impl FileBrowser {
    fn new(
        kit: &Toolkit,
        files: &Rc<AssetFiles>,
        title: &str,
        request: FileRequest,
        result: impl Fn(&Path) + 'static,
    ) -> Option<Self> {
        // Everything is in a folder without a name.
        let is_there = |folder: &PathBuf| {
            let has_name = !folder.as_os_str().is_empty();
            has_name && (folder.is_dir() || fs::create_dir_all(folder).is_ok())
        };
        let first = request.roots.first().filter(|first| is_there(first))?;
        let rest = request.roots[1..].iter().filter(|folder| is_there(folder));
        let folders: Vec<_> = std::iter::once(first).chain(rest).cloned().collect();
        let is_several = folders.len() > 1;
        let root = if is_several {
            FileNode::of_folders(first, folders.clone(), Rc::clone(files))
        } else {
            FileNode::new(first, Rc::clone(files))
        };
        if let Some(filter) = request.filter {
            root.set_filter(move |node| filter(node));
        }

        let field = kit.element(TextField::new(kit));
        field.layout().width(FULL).min_width(0.0).height(14.0);
        let tools = kit.element(Plain);
        tools.layout().width(FULL).gap_all(2.0);
        tools.layout().flex_direction(FlexDirection::Row);
        set_displayed(&tools, request.features.open_folder);

        let (rows, icons) = (kit.clone(), FileIcons::default());
        let root_name = request.root_name;
        let tree = TreeList::new(kit, move |node: &FileNode| {
            let name = node.name();
            let picture = if node.is_dir() {
                icon("folder")
            } else {
                icons.get(name.rsplit('.').next().unwrap_or_default())
            };
            let text = if is_several && node.depth() == 1 {
                root_name(node.key())
            } else {
                name.into_owned()
            };
            rows.icon_row(Some(picture), Text::literal(text))
        });
        let tree = kit.element(tree);
        if let Some(list) = tree.widget::<TreeList<FileNode>>() {
            list.set_options(TreeOptions {
                hides_root: is_several,
                ..TreeOptions::default()
            });
            list.set_root(Some(root.clone()));
        }
        let scroller = kit.element(ScrollerView::new(kit));
        scroller.layout().width(FULL).height(180.0);
        tree.mark_as_internal();
        if let Some(view) = scroller.widget::<ScrollerView>() {
            view.container.add_child(&tree);
        }
        let browser = Self {
            kit: kit.clone(),
            own: Own::default(),
            field,
            tools,
            tree,
            scroller,
            title: title.to_owned(),
            files: Rc::clone(files),
            folders,
            root,
            picks_existing: request.picks_existing,
            features: request.features,
            result: Rc::new(result),
            is_picking: Cell::new(false),
        };
        browser.pick(request.initial.as_deref());
        Some(browser)
    }

    fn list(&self) -> Option<&TreeList<FileNode>> {
        self.tree.widget()
    }

    // ---- files ----

    /// `AssetFiles.exists`, and where it is read from.
    fn find(&self, path: &Path) -> Option<PathBuf> {
        self.files.locate(path)
    }

    /// `AssetFiles.isDirectory`.
    fn is_dir(&self, path: &Path) -> bool {
        self.find(path).is_some_and(|path| path.is_dir())
    }

    /// `openTargetDir` — the folder that is picked, or the one the picked file is in, or else the first.
    fn open_folder(&self) -> PathBuf {
        let picked = self.list().and_then(|list| list.selected().pop());
        let folder = picked.and_then(|node| self.folder_of(node.key()));
        folder.unwrap_or_else(|| self.folders[0].clone())
    }

    /// `path` if that is a folder, or else the one it is in.
    fn folder_of(&self, path: &Path) -> Option<PathBuf> {
        let folder = if self.is_dir(path) {
            path
        } else {
            path.parent()?
        };
        self.is_dir(folder).then(|| folder.to_owned())
    }

    /// `typedTarget` and `resolveTypedPath` — what the field names. A picker's has the path of what is
    /// picked, as it is spelled there, so one that is not whole is from where the game runs. That of
    /// something new is from [the open folder](Self::open_folder), and without one it is that folder.
    fn typed(&self) -> PathBuf {
        let text = self.field.widget::<TextField>().map(TextField::raw_text);
        let text = text.unwrap_or_default();
        // As it is, if there is one: a name may begin or end with a space.
        if self.picks_existing && self.find(Path::new(&text)).is_some() {
            return PathBuf::from(text);
        }
        let text = text.trim();
        let inner = text
            .strip_prefix('"')
            .and_then(|text| text.strip_suffix('"'));
        let text = inner.unwrap_or(text);
        if text.trim().is_empty() {
            return self.open_folder();
        }
        if self.picks_existing {
            PathBuf::from(text)
        } else {
            self.open_folder().join(text)
        }
    }

    /// `isWithinAny` — whether `path` is in one of the folders, with everything in it that leads elsewhere
    /// followed.
    fn is_inside(&self, path: &Path) -> bool {
        // Where a link leads that leads nowhere cannot be known, and writing to it would make that.
        let is_dangling = |path: &Path| path.is_symlink() && !path.exists();
        if path.ancestors().any(is_dangling) {
            return false;
        }
        let path = canonical(path);
        let mut folders = self.folders.iter().map(|folder| canonical(folder));
        folders.any(|folder| path.starts_with(folder))
    }

    /// `findVisibleFileNode` — the node of a file, if it is shown.
    fn node_of(&self, path: &Path) -> Option<FileNode> {
        let path = canonical(path);
        let tops = if self.root.holds_folders() {
            self.root.children()
        } else {
            vec![self.root.clone()]
        };
        tops.into_iter().find_map(|top| {
            let folder = canonical(top.key());
            let mut names = path.strip_prefix(&folder).ok()?.iter();
            names.try_fold(top, |node, name| {
                let child = node.key().join(name);
                let child = canonical(&child);
                let mut children = node.children().into_iter();
                children.find(|other| canonical(other.key()) == child)
            })
        })
    }

    /// `applyFileDialogDefault` and `FileDialogDefaults.resolve` — picks `path` in the tree, and writes it
    /// in the field. False when it is not shown: of something new, the folder it would be in.
    fn pick(&self, path: Option<&Path>) -> bool {
        let Some(path) = path else {
            return false;
        };
        let is_name = !self.picks_existing && !self.is_dir(path);
        let node = if is_name {
            let folder = path.parent().filter(|parent| *parent != Path::new(""));
            self.node_of(folder.unwrap_or(&self.folders[0]))
        } else {
            self.node_of(path)
        };
        let text = match &node {
            _ if is_name => name_of(path),
            Some(node) if self.picks_existing => node.key().to_string_lossy().into_owned(),
            _ => String::new(),
        };
        self.write(text);
        if let (Some(node), Some(list)) = (&node, self.list()) {
            list.expand_along_path(node);
            list.set_selected([node.clone()], false);
        }
        node.is_some()
    }

    fn write(&self, text: String) {
        if let Some(field) = self.field.widget::<TextField>() {
            field.set_value(text, false);
        }
    }

    // ---- what the buttons do ----

    fn dialog(&self) -> Option<UIElement> {
        let own = self.own.get()?;
        let mut above = own.ancestors();
        above.find(|element| element.widget::<Dialog>().is_some())
    }

    /// `navigate` — goes to `path`, or says why not.
    pub fn go_to(&self, path: &Path) -> bool {
        if !self.is_inside(path) {
            self.complain(OUTSIDE);
            return false;
        }
        // Looked for first, so that what is typed stays when it is not there.
        let folder = if self.picks_existing || self.is_dir(path) {
            Some(path)
        } else {
            path.parent()
        };
        if folder.and_then(|folder| self.node_of(folder)).is_none() {
            self.complain(NOT_FOUND);
            return false;
        }
        self.pick(Some(path))
    }

    /// Shows the folder of what is typed in the system's window.
    fn show_outside(&self) {
        let path = self.typed();
        if !self.is_inside(&path) {
            self.complain(OUTSIDE);
            return;
        }
        // `navigationDirectory`. A picker's file has to be there, and a new one only its folder.
        let is_known = !self.picks_existing || self.find(&path).is_some();
        match self.folder_of(&path).filter(|_| is_known) {
            Some(folder) => self.kit.game.open_folder(&folder),
            None => self.complain(NOT_FOUND),
        }
    }

    /// Has the user pick a folder in the system's window, and goes there. The name of a new file stays.
    fn pick_outside(&self) {
        let Some(own) = self.own.get().filter(|_| !self.is_picking.replace(true)) else {
            return;
        };
        let path = self.typed();
        let folder = self.folder_of(&path).filter(|_| self.is_inside(&path));
        let folder = folder.unwrap_or_else(|| self.open_folder());
        let keeps_name = !self.picks_existing && !self.is_dir(&path);
        let name = keeps_name.then(|| name_of(&path));
        let title = self.kit.game.localization().format(&self.title, &[]);
        let own = own.downgrade();
        let picked = move |folder: Option<PathBuf>| {
            let own = own.upgrade();
            let Some(browser) = own.as_ref().and_then(UIElement::widget::<Self>) else {
                return;
            };
            browser.is_picking.set(false);
            // It may have been closed meanwhile.
            let Some(dialog) = browser.dialog().filter(|dialog| dialog.ui().is_some()) else {
                return;
            };
            dialog.focus();
            if let Some(folder) = folder.filter(|folder| folder.is_dir()) {
                browser.go_to(&match name {
                    Some(name) => folder.join(name),
                    None => folder,
                });
            }
        };
        // Some take no `.` or `..` on the way there.
        let folder = canonical(&folder);
        self.kit.game.pick_folder(&title, &folder, Box::new(picked));
    }

    /// The confirm button — closes the dialog, and gives what is typed to whoever asked, or says why not.
    pub fn confirm(&self) {
        let has_text = self
            .field
            .widget::<TextField>()
            .is_some_and(|field| !field.raw_text().trim().is_empty());
        let path = self.typed();
        let Some(dialog) = self.dialog() else {
            return;
        };
        let above = dialog.parent();
        if let Some(dialog) = dialog.widget::<Dialog>() {
            dialog.close();
        }
        if self.picks_existing && !has_text {
            return;
        }
        let is_there = if self.picks_existing {
            self.find(&path).is_some()
        } else {
            self.folder_of(&path).is_some()
        };
        let is_new = has_text && !self.picks_existing;
        let error = match (self.is_inside(&path), is_there) {
            (false, _) => OUTSIDE,
            (true, false) => NOT_FOUND,
            (true, true) if is_new && !is_valid_name(&name_of(&path)) => INVALID_NAME,
            (true, true) => {
                (self.result)(&path);
                return;
            }
        };
        if let Some(above) = above {
            let notice = Dialog::notice(&self.kit, "editor.error", error);
            if let Some(dialog) = notice.widget::<Dialog>() {
                dialog.show(&above);
            }
        }
    }

    /// `showFileDialogError` and `showError`.
    fn complain(&self, error: &str) {
        self.show_nested(&Dialog::notice(&self.kit, "editor.error", error));
    }

    /// `showNested` — shows another dialog over this one, which stays.
    fn show_nested(&self, nested: &UIElement) {
        let dialog = self.dialog();
        let Some((dialog, above)) =
            dialog.and_then(|dialog| Some((dialog.clone(), dialog.parent()?)))
        else {
            return;
        };
        if let (Some(dialog), Some(nested_dialog)) = (dialog.widget::<Dialog>(), nested.widget()) {
            let nested_dialog: &Dialog = nested_dialog;
            dialog.add_external(nested);
            nested_dialog.show(&above);
        }
    }

    // ---- the menu ----

    /// `FileDialogActions.openContextMenu` — what can be done to the file under the pointer, or without one
    /// in the first folder. `None` when that is nothing.
    pub fn open_context_menu(&self, at: Vec2) -> Option<UIElement> {
        let node = self.list()?.hovered().unwrap_or_else(|| self.root.clone());
        let path = node.key().clone();
        let mut menu = MenuBuilder::default();
        // Into the folder, or next to the file.
        let folder = self.folder_of(&path);
        let folder = folder.filter(|folder| self.is_inside(folder));
        if let Some(folder) = folder.filter(|_| self.features.new_folder) {
            menu.leaf(
                (icon("folder"), "ldlib.gui.file_dialog.new_folder"),
                self.action(move |browser| browser.ask_new_folder(&folder)),
            );
        }
        // The folders of the dialog stay, and what is not ours to move: what the packs hold, and mounts.
        let is_top = node == self.root || self.root.holds_folders() && node.depth() == 1;
        let holds_top = || {
            let path = canonical(&path);
            let mut folders = self.folders.iter();
            folders.any(|folder| canonical(folder).starts_with(&path))
        };
        // By the folder it is in: a link that leads out is here itself, and what it leads to is not.
        let is_here = path.parent().is_some_and(|folder| self.is_inside(folder));
        let is_movable = is_here
            && !is_top
            && !holds_top()
            && !self.files.holds_packed(&path)
            && !self.files.mounts.holds_mount(&path);
        if is_movable && self.features.rename {
            let path = path.clone();
            menu.leaf(
                (icon("edit_file"), "ldlib.gui.file_dialog.rename"),
                self.action(move |browser| browser.ask_rename(&path)),
            );
        }
        if is_movable && self.features.delete {
            menu.leaf(
                (icon("remove_file"), "ldlib.gui.file_dialog.delete"),
                self.action(move |browser| browser.ask_delete(&path)),
            );
        }
        let dialog = self.dialog()?;
        let menu = Menu::open(&self.kit, &dialog.ui()?, &menu.build(), at)?;
        // It is in the root, and still part of this.
        dialog.widget::<Dialog>()?.add_external(&menu);
        Some(menu)
    }

    /// Something for a menu or a dialog to do, that holds this weakly.
    fn action<F: Fn(&Self) + 'static>(&self, run: F) -> impl Fn() + 'static + use<F> {
        let own = self.own.get().map(|own| own.downgrade());
        move || {
            let own = own.as_ref().and_then(|own| own.upgrade());
            if let Some(browser) = own.as_ref().and_then(UIElement::widget::<Self>) {
                run(browser);
            }
        }
    }

    /// `promptName` — asks for a name, and does something with one a file can have. What that returns is
    /// what went wrong.
    fn ask_name(
        &self,
        title: &str,
        initial: &str,
        run: impl Fn(&str) -> Result<(), &'static str> + 'static,
    ) {
        let own = self.own.get().map(|own| own.downgrade());
        let named = move |name: &str| {
            let name = name.trim();
            let done = if is_valid_name(name) {
                run(name)
            } else {
                Err(INVALID_NAME)
            };
            let own = own.as_ref().and_then(|own| own.upgrade());
            let browser = own.as_ref().and_then(UIElement::widget::<Self>);
            if let (Some(browser), Err(error)) = (browser, done) {
                browser.complain(error);
            }
        };
        let dialog = Dialog::text(&self.kit, title, initial, |_| true, named);
        self.show_nested(&dialog);
    }

    /// `newFolder`.
    fn ask_new_folder(&self, folder: &Path) {
        let (folder, files) = (folder.to_owned(), Rc::clone(&self.files));
        self.ask_name("ldlib.gui.file_dialog.new_folder", "", move |name| {
            let made = folder.join(name);
            if is_taken(&files, &made) {
                return Err(NAME_EXISTS);
            }
            fs::create_dir_all(made).map_err(|_| FAILED)
        });
    }

    /// `rename`.
    fn ask_rename(&self, path: &Path) {
        let (path, files) = (path.to_owned(), Rc::clone(&self.files));
        let initial = name_of(&path);
        self.ask_name("ldlib.gui.file_dialog.rename", &initial, move |name| {
            // As it was shown, which may not be all there is to it.
            if name == name_of(&path).trim() {
                return Ok(());
            }
            let renamed = path.with_file_name(name);
            // Another spelling of its own name is not another file. What a link leads to is.
            let is_link = path.is_symlink() || renamed.is_symlink();
            let is_own = !is_link && canonical(&renamed) == canonical(&path);
            if !is_own && is_taken(&files, &renamed) {
                return Err(NAME_EXISTS);
            }
            fs::rename(&path, renamed).map_err(|_| FAILED)
        });
    }

    /// `delete`.
    fn ask_delete(&self, path: &Path) {
        let lang = self.kit.game.localization();
        let question = lang.format("ldlib.gui.file_dialog.delete.confirm", &[&name_of(path)]);
        let path = path.to_owned();
        let delete = self.action(move |browser| {
            if !delete(&path) {
                browser.complain(FAILED);
            }
        });
        let title = "ldlib.gui.file_dialog.delete";
        let question = Text::literal(question);
        let dialog = Dialog::check(&self.kit, title, question, move |is_sure| {
            if is_sure {
                delete();
            }
        });
        self.show_nested(&dialog);
    }
}

/// Whether there is something of that name, be it a link that leads nowhere.
pub(crate) fn is_taken(files: &AssetFiles, path: &Path) -> bool {
    files.locate(path).is_some() || path.is_symlink()
}

/// `isValidName` — whether a file can have that name, wherever it is taken.
pub(crate) fn is_valid_name(name: &str) -> bool {
    let is_wrong = |c: char| r#"\/:*?"<>|"#.contains(c) || c.is_control();
    !name.trim().is_empty() && name != "." && name != ".." && !name.contains(is_wrong)
}

/// `deleteRecursively` — deletes a file, or a folder with everything in it. A link is taken away, and what
/// it leads to stays.
pub(crate) fn delete(path: &Path) -> bool {
    let is_folder = fs::symlink_metadata(path).is_ok_and(|data| data.is_dir());
    if is_folder {
        return fs::remove_dir_all(path).is_ok();
    }
    // A link to a folder is one to Windows, and is taken away like an empty one.
    fs::remove_file(path).is_ok() || fs::remove_dir(path).is_ok()
}

/// `File.getCanonicalFile` — the one path of a file, with links followed and in the case it has. As much of
/// it as is there: Rust's own only takes what is.
pub(crate) fn canonical(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut above = path.ancestors();
    let known = above.find_map(|above| {
        let rest = path.strip_prefix(above).ok()?;
        Some((fs::canonicalize(above).ok()?, rest))
    });
    let Some((mut known, rest)) = known else {
        return path;
    };
    // What is not there has no links in it, so `..` is the folder before.
    for part in rest.components() {
        match part {
            std::path::Component::ParentDir => {
                known.pop();
            }
            part => known.push(part),
        }
    }
    known
}

impl Widget for FileBrowser {
    fn element_name(&self) -> &str {
        "file-browser"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.layout().width(FULL).gap_all(2.0);
        element.add_child(&self.field);
        type Run = fn(&FileBrowser);
        let tools: [(&str, &str, &str, Run); 3] = [
            (
                "right",
                "ldlib.gui.file_dialog.jump_to",
                "__file-dialog_jump-to__",
                |own| {
                    own.go_to(&own.typed());
                },
            ),
            (
                "folder",
                "ldlib.gui.tips.open_folder",
                "__file-dialog_open-folder__",
                Self::show_outside,
            ),
            (
                "open_file",
                "ldlib.gui.file_dialog.select_folder",
                "__file-dialog_choose-folder__",
                Self::pick_outside,
            ),
        ];
        for (picture, tooltip, class, run) in tools {
            let tool = self.kit.element(Button::new(&self.kit));
            tool.add_class(class);
            let layout = tool.layout();
            layout.width(14.0).height(14.0).padding_all(3.0);
            layout.flex_shrink(Some(0.0));
            tool.style().set_tooltips(vec![tooltip.to_owned()]);
            let inner = self.kit.part("__white_icon__");
            inner.layout().width(FULL).height(FULL);
            inner.style().set_background(icon(picture));
            tool.add_child(&inner);
            if let Some(button) = tool.widget::<Button>() {
                button.show_text(false);
                button.on_click(method(element, move |own: &Self, _| run(own)));
            }
            self.tools.add_child(&tool);
        }
        element.add_child(&self.tools);
        element.add_child(&self.scroller);

        if let Some(list) = self.list() {
            let own = element.downgrade();
            list.on_select(move |nodes| {
                let own = own.upgrade();
                let own = own.as_ref().and_then(UIElement::widget::<Self>);
                if let (Some(own), Some(node)) = (own, nodes.first()) {
                    own.write(match (own.picks_existing, node.is_file()) {
                        (true, _) => node.key().to_string_lossy().into_owned(),
                        (false, true) => node.name().into_owned(),
                        (false, false) => String::new(),
                    });
                }
            });
            let own = element.downgrade();
            list.on_double_click(move |node| {
                let own = own.upgrade();
                let own = own.as_ref().and_then(UIElement::widget::<Self>);
                if let Some(own) = own.filter(|own| own.picks_existing && node.is_file()) {
                    own.confirm();
                }
            });
        }
        // At the view, so that there is a menu below the last row as well.
        self.scroller.on(
            EventKind::MouseDown,
            method(element, |own: &Self, event| {
                if event.button == 1 {
                    own.open_context_menu(event.position);
                }
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::time::Instant;

    use super::super::fixture::{Bench, click, of};
    use super::*;
    use crate::gui::ui::elements::text::TextElement;
    use crate::gui::ui::widget::ModularUI;
    use crate::utils::assets::{AssetLayer, AssetMounts, PackAssets};
    use crate::utils::scope::Scope;

    /// Folders of this test's own, gone at the end of it: `files` with `sub/deep.txt`, `a.txt` and
    /// `b.png`, and `other` with `c.txt`.
    struct Fixture {
        dir: PathBuf,
        bench: Bench,
        ui: ModularUI,
        files: Rc<AssetFiles>,
        given: Rc<RefCell<Vec<PathBuf>>>,
        _scope: Scope<'static>,
    }

    impl Fixture {
        fn new(test: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("ldlib2-files-{}-{test}", std::process::id()));
            fs::create_dir_all(dir.join("files").join("sub")).unwrap();
            fs::create_dir_all(dir.join("other")).unwrap();
            for file in [
                "files/a.txt",
                "files/b.png",
                "files/sub/deep.txt",
                "other/c.txt",
            ] {
                fs::write(dir.join(file), file).unwrap();
            }
            let remove = dir.clone();
            let scope = Scope::new(move || {
                let _ = fs::remove_dir_all(remove);
            });
            let bench = Bench::new();
            let root = bench.kit.element("root", "width: 100%; height: 100%");
            let ui = bench.kit.run(&root, 400, 400, "");
            let files = Rc::new(AssetFiles {
                mounts: AssetMounts::new(&dir),
                packs: PackAssets::default(),
            });
            Self {
                dir,
                bench,
                ui,
                files,
                given: Rc::default(),
                _scope: scope,
            }
        }

        fn path(&self, path: &str) -> PathBuf {
            path.split('/')
                .fold(self.dir.clone(), |dir, name| dir.join(name))
        }

        fn request(&self, picks_existing: bool) -> FileRequest {
            FileRequest::new(self.path("files"), picks_existing)
        }

        fn open(&self, request: FileRequest) -> UIElement {
            let given = Rc::clone(&self.given);
            let give = move |path: &Path| given.borrow_mut().push(path.to_owned());
            let files = &self.files;
            let dialog = file_dialog(&self.bench.tools, files, "title", request, give).unwrap();
            assert!(of::<Dialog>(&dialog).show(self.ui.root()));
            self.ui.settle();
            dialog
        }

        fn press(&self, element: &UIElement, button: i32) {
            let at = element.position() + element.size() / 2.0;
            self.ui.mouse_moved(at);
            self.ui.mouse_pressed(at, button);
            self.ui.mouse_released(at, button, Instant::now());
            self.ui.settle();
        }

        fn confirm(&self, dialog: &UIElement) -> Vec<PathBuf> {
            let button = dialog.select(".__dialog_button-container__ .__confirm-button__");
            self.press(&button[0], 0);
            assert_eq!(dialog.parent(), None);
            self.given.take()
        }

        /// What the one notice says that is shown. Closes it.
        fn complaint(&self) -> String {
            let dialogs = self.ui.root().select("dialog");
            let notice = dialogs.last().unwrap();
            let labels = notice.select(".__dialog_content-container__ label");
            let text = of::<TextElement>(&labels[0]).value().0[0].content.clone();
            self.press(&notice.select(".__confirm-button__")[0], 0);
            text
        }

        /// Opens the menu of a row, or of the empty part, and says what is in it.
        fn menu(&self, dialog: &UIElement, name: Option<&str>) -> Option<UIElement> {
            match name {
                Some(name) => self.press(&row(dialog, name), 1),
                None => {
                    let view = dialog.select("scroller-view").remove(0);
                    let at = view.position() + view.size() - Vec2::splat(12.0);
                    self.ui.mouse_moved(at);
                    self.ui.mouse_pressed(at, 1);
                    self.ui.settle();
                }
            }
            self.ui.root().select("menu").pop()
        }

        fn pick(&self, menu: &UIElement, index: usize) {
            let entry = of::<Menu>(menu).entries()[index].1.clone();
            self.press(&entry, 0);
        }

        /// Answers the question for a name that is shown.
        fn answer(&self, name: &str) {
            let dialog = self.ui.root().select("dialog").pop().unwrap();
            let field = dialog.select("text-field").remove(0);
            of::<TextField>(&field).select(0, 99).insert(name);
            self.press(&dialog.select(".__confirm-button__")[0], 0);
        }

        fn refresh(&self, dialog: &UIElement) {
            for (node, _) in rows(dialog) {
                node.invalidate();
            }
            self.ui.tick();
            self.ui.settle();
        }
    }

    /// The [`FileBrowser`] of a dialog.
    fn browser(dialog: &UIElement) -> UIElement {
        of::<Dialog>(dialog).content.children().remove(0)
    }

    fn rows(dialog: &UIElement) -> Vec<(FileNode, UIElement)> {
        let browser = browser(dialog);
        let list = of::<FileBrowser>(&browser).list();
        list.unwrap().rows()
    }

    fn names(dialog: &UIElement) -> Vec<String> {
        let rows = rows(dialog);
        rows.iter()
            .map(|(node, _)| node.name().into_owned())
            .collect()
    }

    fn row(dialog: &UIElement, name: &str) -> UIElement {
        rows(dialog)
            .into_iter()
            .find(|(node, _)| *node.name() == *name)
            .unwrap()
            .1
    }

    fn typed(dialog: &UIElement) -> String {
        let browser = browser(dialog);
        of::<TextField>(&of::<FileBrowser>(&browser).field).raw_text()
    }

    fn type_in(dialog: &UIElement, text: &str) {
        let browser = browser(dialog);
        of::<TextField>(&of::<FileBrowser>(&browser).field).set_value(text.to_owned(), false);
    }

    #[test]
    fn a_file_is_picked_from_the_tree() {
        let test = Fixture::new("pick");
        let dialog = test.open(test.request(true));
        assert_eq!(names(&dialog), ["files"]);
        test.press(&row(&dialog, "files").children()[0], 0);
        assert_eq!(names(&dialog), ["files", "sub", "a.txt", "b.png"]);
        test.press(&row(&dialog, "a.txt"), 0);
        assert_eq!(PathBuf::from(typed(&dialog)), test.path("files/a.txt"));
        assert_eq!(test.confirm(&dialog), [test.path("files/a.txt")]);

        // A double click does it at once.
        let dialog = test.open(FileRequest {
            initial: Some(test.path("files/sub")),
            ..test.request(true)
        });
        assert_eq!(names(&dialog), ["files", "sub", "a.txt", "b.png"]);
        let at = row(&dialog, "b.png").position() + Vec2::new(30.0, 5.0);
        click(&test.ui, at.x, at.y);
        click(&test.ui, at.x, at.y);
        assert_eq!(
            (test.given.take(), dialog.parent()),
            (vec![test.path("files/b.png")], None)
        );
    }

    #[test]
    fn a_picker_takes_only_what_is_there_and_inside() {
        let test = Fixture::new("inside");
        let confirm = |text: String| {
            let dialog = test.open(test.request(true));
            type_in(&dialog, &text);
            test.confirm(&dialog)
        };
        let path = |path: &str| test.path(path).to_string_lossy().into_owned();
        assert_eq!(confirm(String::new()), [""; 0].map(PathBuf::from));
        assert!(
            test.ui.root().select("dialog").is_empty(),
            "nothing is said"
        );
        let quoted = format!("\"{}\"", path("files/a.txt"));
        assert_eq!(confirm(quoted), [test.path("files/a.txt")]);
        assert!(confirm(path("files/none.txt")).is_empty());
        assert_eq!(test.complaint(), NOT_FOUND);
        assert!(confirm(path("other/c.txt")).is_empty());
        assert_eq!(test.complaint(), OUTSIDE);
        assert!(confirm(path("files/../other/c.txt")).is_empty());
        assert_eq!(test.complaint(), OUTSIDE);
        assert!(
            confirm(path("files2")).is_empty(),
            "it only starts the same"
        );
        assert_eq!(test.complaint(), OUTSIDE);
    }

    #[test]
    fn something_new_gets_a_name_in_a_folder() {
        let test = Fixture::new("new");
        let dialog = test.open(FileRequest {
            initial: Some(test.path("files/sub/new.txt")),
            ..test.request(false)
        });
        assert_eq!(typed(&dialog), "new.txt");
        assert_eq!(names(&dialog), ["files", "sub", "a.txt", "b.png"]);
        assert_eq!(test.confirm(&dialog), [test.path("files/sub/new.txt")]);

        // A file in the tree gives its name, and a folder takes it away.
        let dialog = test.open(test.request(false));
        test.press(&row(&dialog, "files").children()[0], 0);
        test.press(&row(&dialog, "a.txt"), 0);
        assert_eq!(typed(&dialog), "a.txt");
        test.press(&row(&dialog, "sub"), 0);
        assert_eq!(typed(&dialog), "");
        type_in(&dialog, "x.txt");
        assert_eq!(test.confirm(&dialog), [test.path("files/sub/x.txt")]);

        let dialog = test.open(test.request(false));
        type_in(&dialog, "x.txt");
        assert_eq!(test.confirm(&dialog), [test.path("files/x.txt")]);
        let dialog = test.open(test.request(false));
        type_in(&dialog, "../x.txt");
        assert!(test.confirm(&dialog).is_empty());
        assert_eq!(test.complaint(), OUTSIDE);
    }

    #[test]
    fn only_some_files_are_shown() {
        let test = Fixture::new("filter");
        let dialog = test.open(FileRequest {
            filter: Some(suffix_filter(&[".TXT"])),
            initial: Some(test.path("files/a.txt")),
            ..test.request(true)
        });
        assert_eq!(names(&dialog), ["files", "sub", "a.txt"]);
        // One that is not shown cannot be gone to, and what was typed stays.
        let own = browser(&dialog);
        let own = of::<FileBrowser>(&own);
        assert!(!own.go_to(&test.path("files/b.png")));
        assert_eq!(test.complaint(), NOT_FOUND);
        assert!(dialog.parent().is_some());
        assert!(typed(&dialog).ends_with("a.txt"));
        assert!(own.go_to(&test.path("files/sub/deep.txt")));
        assert_eq!(names(&dialog), ["files", "sub", "deep.txt", "a.txt"]);
        assert!(typed(&dialog).ends_with("deep.txt"));
    }

    #[test]
    fn several_folders_are_side_by_side() {
        let test = Fixture::new("several");
        let request = FileRequest {
            roots: vec![test.path("files"), test.path("made"), test.path("other")],
            root_name: Rc::new(|path| format!("<{}>", name_of(path))),
            initial: Some(test.path("other/c.txt")),
            ..test.request(true)
        };
        let dialog = test.open(request);
        assert!(test.path("made").is_dir());
        assert_eq!(names(&dialog), ["files", "made", "other", "c.txt"]);
        let label = row(&dialog, "made").select("text").remove(0);
        assert_eq!(of::<TextElement>(&label).value(), Text::literal("<made>"));
        assert_eq!(test.confirm(&dialog), [test.path("other/c.txt")]);

        // A folder where there is a file cannot be made.
        let kit = &test.bench.tools;
        let request = FileRequest::new(test.path("files/a.txt"), true);
        assert!(file_dialog(kit, &test.files, "", request, |_| {}).is_none());
        let none = FileRequest {
            roots: Vec::new(),
            ..test.request(true)
        };
        assert!(file_dialog(kit, &test.files, "", none, |_| {}).is_none());
    }

    #[test]
    fn folders_are_made_renamed_and_deleted_from_the_menu() {
        let test = Fixture::new("menu");
        let dialog = test.open(FileRequest {
            initial: Some(test.path("files/a.txt")),
            ..test.request(true)
        });
        // Below the last row it is about the whole folder, which cannot go.
        let menu = test.menu(&dialog, None).unwrap();
        assert_eq!(of::<Menu>(&menu).entries().len(), 1);
        test.pick(&menu, 0);
        test.answer("made");
        assert!(test.path("files/made").is_dir() && dialog.parent().is_some());
        test.refresh(&dialog);
        assert_eq!(names(&dialog), ["files", "made", "sub", "a.txt", "b.png"]);

        let menu = test.menu(&dialog, Some("a.txt")).unwrap();
        assert_eq!(of::<Menu>(&menu).entries().len(), 3);
        test.pick(&menu, 1);
        test.answer("b.png");
        assert_eq!(test.complaint(), NAME_EXISTS);
        let menu = test.menu(&dialog, Some("a.txt")).unwrap();
        test.pick(&menu, 1);
        test.answer("a/b");
        assert_eq!(test.complaint(), INVALID_NAME);
        let menu = test.menu(&dialog, Some("a.txt")).unwrap();
        test.pick(&menu, 1);
        test.answer(" z.txt ");
        assert!(test.path("files/z.txt").is_file() && !test.path("files/a.txt").exists());

        // Only after asking.
        let menu = test.menu(&dialog, Some("sub")).unwrap();
        test.pick(&menu, 2);
        let question = test.ui.root().select("dialog").pop().unwrap();
        test.press(&question.select(".__reject-button__")[0], 0);
        assert!(test.path("files/sub/deep.txt").is_file());
        let menu = test.menu(&dialog, Some("sub")).unwrap();
        test.pick(&menu, 2);
        let question = test.ui.root().select("dialog").pop().unwrap();
        test.press(&question.select(".__confirm-button__")[0], 0);
        assert!(!test.path("files/sub").exists());
        test.refresh(&dialog);
        assert_eq!(names(&dialog), ["files", "made", "b.png", "z.txt"]);
        assert!(test.path("other/c.txt").is_file());
    }

    #[test]
    fn a_plain_picker_and_what_packs_hold_have_no_menu() {
        let mut test = Fixture::new("packed");
        let dialog = test.open(FileRequest {
            features: FileFeatures::NONE,
            ..test.request(true)
        });
        let own = browser(&dialog);
        assert!(!of::<FileBrowser>(&own).tools.is_displayed());
        assert!(test.menu(&dialog, Some("files")).is_none());
        of::<Dialog>(&dialog).close();

        let own = test.path("ldlib2/assets/demo");
        fs::create_dir_all(&own).unwrap();
        fs::create_dir_all(test.path("pack/demo")).unwrap();
        fs::write(test.path("pack/demo/theirs.ui"), "").unwrap();
        let mut packs = PackAssets::new([AssetLayer {
            root: test.path("pack"),
            source: "pack".to_owned(),
        }]);
        packs.register_suffix(".ui");
        test.files = Rc::new(AssetFiles {
            mounts: AssetMounts::new(&test.dir),
            packs,
        });
        let dialog = test.open(FileRequest {
            initial: Some(own.join("theirs.ui")),
            ..FileRequest::new(&own, true)
        });
        assert_eq!(names(&dialog), ["demo", "theirs.ui"]);
        let menu = test.menu(&dialog, Some("theirs.ui")).unwrap();
        assert_eq!(of::<Menu>(&menu).entries().len(), 1, "only a new folder");
        of::<Menu>(&menu).close();
        assert_eq!(test.confirm(&dialog), [own.join("theirs.ui")]);
    }

    #[test]
    fn the_systems_windows_are_the_games() {
        let test = Fixture::new("system");
        let dialog = test.open(test.request(false));
        let tool = |class: &str| test.press(&dialog.select(class)[0], 0);
        type_in(&dialog, "sub/new.txt");
        tool(".__file-dialog_open-folder__");
        assert_eq!(
            test.bench.game.opened.take(),
            [test.path("files").join("sub")]
        );
        type_in(&dialog, "nowhere/new.txt");
        tool(".__file-dialog_open-folder__");
        assert_eq!(test.complaint(), NOT_FOUND);

        type_in(&dialog, "new.txt");
        tool(".__file-dialog_choose-folder__");
        assert_eq!(typed(&dialog), "new.txt", "the user closed it");
        test.bench.game.picks.replace(Some(test.path("files/sub")));
        tool(".__file-dialog_choose-folder__");
        assert_eq!(typed(&dialog), "new.txt");
        let own = browser(&dialog);
        assert_eq!(
            of::<FileBrowser>(&own).open_folder(),
            test.path("files/sub")
        );
        test.bench.game.picks.replace(Some(test.path("other")));
        tool(".__file-dialog_choose-folder__");
        assert_eq!(test.complaint(), OUTSIDE);

        type_in(&dialog, "deep.txt");
        tool(".__file-dialog_jump-to__");
        assert_eq!(test.confirm(&dialog), [test.path("files/sub/deep.txt")]);
    }

    /// Makes a link to a folder. On Windows a junction, which takes no rights.
    fn link(link: &Path, to: &Path) {
        #[cfg(windows)]
        {
            let mut command = std::process::Command::new("cmd");
            command.args(["/C", "mklink", "/J"]).arg(link).arg(to);
            assert!(command.output().unwrap().status.success());
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(to, link).unwrap();
    }

    #[test]
    fn nothing_is_done_through_a_link_that_leads_out() {
        let test = Fixture::new("links");
        fs::create_dir_all(test.path("other/work")).unwrap();
        link(&test.path("files/out"), &test.path("other"));
        link(&test.path("files/twin"), &test.path("files/sub"));
        let dialog = test.open(FileRequest {
            initial: Some(test.path("files/a.txt")),
            ..test.request(true)
        });
        let own = browser(&dialog);
        let list = of::<FileBrowser>(&own).list().unwrap();
        let node = |name: &str| {
            let rows = list.rows().into_iter();
            let mut rows = rows.filter(|(node, _)| *node.name() == *name);
            rows.next().unwrap().0
        };
        list.set_expanded(&node("out"), true);
        test.ui.settle();
        assert!(test.menu(&dialog, Some("work")).is_none());
        assert!(test.menu(&dialog, Some("c.txt")).is_none());

        // The link itself can go, and what it leads to stays.
        let menu = test.menu(&dialog, Some("out")).unwrap();
        assert_eq!(
            of::<Menu>(&menu).entries().len(),
            2,
            "and nothing new in it"
        );
        test.pick(&menu, 1);
        test.press(
            &test
                .ui
                .root()
                .select("dialog")
                .pop()
                .unwrap()
                .select(".__confirm-button__")[0],
            0,
        );
        assert!(!test.path("files/out").exists() && test.path("other/c.txt").is_file());

        // Another name of the same folder is still another name.
        let menu = test.menu(&dialog, Some("twin")).unwrap();
        test.pick(&menu, 1);
        test.answer("sub");
        assert_eq!(test.complaint(), NAME_EXISTS);
        assert!(test.path("files/sub/deep.txt").is_file());
    }

    #[test]
    fn a_link_to_nowhere_leads_out() {
        let test = Fixture::new("dangling");
        fs::create_dir_all(test.path("gone")).unwrap();
        link(&test.path("files/later"), &test.path("gone"));
        fs::remove_dir(test.path("gone")).unwrap();
        let dialog = test.open(test.request(false));
        type_in(&dialog, "later");
        assert!(test.confirm(&dialog).is_empty());
        assert_eq!(test.complaint(), OUTSIDE);
    }

    #[test]
    fn a_folder_of_the_dialog_stays_wherever_it_is() {
        let test = Fixture::new("nested");
        let dialog = test.open(FileRequest {
            roots: vec![test.path("files"), test.path("files/sub")],
            initial: Some(test.path("files/a.txt")),
            ..test.request(true)
        });
        let rows = rows(&dialog);
        assert_eq!(names(&dialog), ["files", "sub", "a.txt", "b.png", "sub"]);
        test.press(&rows[1].1, 1);
        let menu = test.ui.root().select("menu").pop().unwrap();
        assert_eq!(of::<Menu>(&menu).entries().len(), 1, "only a new folder");

        // One without a name would be the whole disk.
        let kit = &test.bench.tools;
        let request = FileRequest::new("", true);
        assert!(file_dialog(kit, &test.files, "", request, |_| {}).is_none());
    }

    #[test]
    fn a_new_file_has_a_name_that_a_file_can_have() {
        let test = Fixture::new("stream");
        for name in ["a.txt:x", "what?", "sub/.."] {
            let dialog = test.open(test.request(false));
            type_in(&dialog, name);
            assert!(test.confirm(&dialog).is_empty(), "{name}");
            assert_eq!(test.complaint(), INVALID_NAME, "{name}");
        }
        // Without one, it is the folder.
        let dialog = test.open(test.request(false));
        assert_eq!(test.confirm(&dialog), [test.path("files")]);
    }

    #[test]
    fn names_that_no_file_can_have() {
        for name in [
            "", "  ", ".", "..", "a/b", "a\\b", "c:", "a?", "\"", "a\u{7}",
        ] {
            assert!(!is_valid_name(name), "{name:?}");
        }
        for name in ["a", "a.b", "...", "ก ข", ".hidden"] {
            assert!(is_valid_name(name), "{name:?}");
        }
    }
}
