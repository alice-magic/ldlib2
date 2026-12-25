//! The menus of the [`AssetBrowser`], and what they do to files: copy, move, rename, delete, and make new
//! ones.
//!
//! A file that is a resource goes by way of its [`ResourceActions`], so that it can be taken back and whatever
//! is open on it follows. Any other is only a file. Moving files can be taken back as well. Deleting them
//! cannot, and says so.

use std::cell::RefCell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::Vec2;

use super::files::{copy_into, is_folder, move_back, move_into, override_packed};
use super::{AssetBrowser, AssetFilter, Copied, SortBy};
use crate::configurator::core::EditAction;
use crate::editor::resource::actions::{add_view_options, is_name_char, show_over};
use crate::editor::resource::grid::weakly;
use crate::editor::resource::provider::is_same_file;
use crate::editor::resource::{
    ResourceActions, ResourceLibrary, ResourcePath, flash, import_files, open_menu, sort_entries,
};
use crate::gui::ui::elements::dialog::Dialog;
use crate::gui::ui::elements::file_dialog::{delete, is_taken, is_valid_name, name_of};
use crate::gui::ui::elements::menu::Menu;
use crate::gui::ui::elements::skin::icon;
use crate::gui::ui::elements::text::Text;
use crate::gui::ui::style::values::Texture;
use crate::gui::ui::util::{ITreeNode, MenuBuilder, MenuKey};
use crate::gui::ui::widget::{UIElement, UIEvent};

const ERROR: &str = "ldlib.gui.file_dialog.error";
const FAILED: &str = "ldlib.gui.file_dialog.failed";
const NAME_EXISTS: &str = "ldlib.gui.file_dialog.name_exists";
const INVALID_NAME: &str = "ldlib.gui.file_dialog.invalid_name";

/// A file that is moved: where it is now, and where it was at first.
type Moved = (PathBuf, PathBuf);

/// A text that is already what it should say, for an entry of a menu, which translates it.
fn literal(text: &str) -> String {
    text.replace('%', "%%")
}

/// The picture in the row of a menu: whatever is first in it, all the way down.
pub(super) fn mark_of(row: UIElement) -> UIElement {
    let mut mark = row;
    while let Some(first) = mark.children().first().cloned() {
        mark = first;
    }
    mark
}

impl AssetBrowser {
    /// An entry that does something with some files.
    fn entry(&self, files: &[PathBuf], run: fn(&Self, &[PathBuf])) -> impl Fn() + 'static {
        let files = files.to_vec();
        let run = self
            .own
            .get()
            .map(|own| weakly(&own, move |own: &Self, ()| run(own, &files)));
        move || {
            if let Some(run) = &run {
                run(());
            }
        }
    }

    fn show(&self, dialog: &UIElement) -> bool {
        show_over(&self.grid.downgrade(), dialog)
    }

    /// `showError`.
    fn complain(&self, info: &str) {
        self.show(&Dialog::notice(&self.kit, ERROR, info));
    }

    // ---- menus ----

    /// The menu for the right button on a file of the grid, or on none.
    pub fn menu(&self, on: Option<&Path>) -> MenuBuilder {
        let selected = self.selected();
        match on {
            _ if self.is_searching() => self.result_menu(on),
            Some(file) if selected.len() > 1 && selected.iter().any(|own| own == file) => {
                self.selection_menu(&selected)
            }
            Some(file) if !is_folder(&self.files, file) => self.file_menu(file),
            folder => self.folder_menu(folder),
        }
    }

    /// `createDirectoryMenu` — for a folder, or the open one: to make something in it, and to paste into it.
    pub(super) fn folder_menu(&self, on: Option<&Path>) -> MenuBuilder {
        let mut menu = MenuBuilder::default();
        let folder = on.map_or_else(|| self.folder(), Path::to_owned);
        let is_open = folder == self.folder();
        let only = std::slice::from_ref(&folder);
        menu.branch((icon("add_file"), "ldlib.gui.editor.menu.new"), |menu| {
            menu.leaf(
                (icon("folder"), "ldlib.gui.file_dialog.new_folder"),
                self.entry(only, |own, folders| own.ask_new_folder(&folders[0])),
            );
            // What makes resources is about the open folder.
            if is_open {
                menu.cross_line();
                self.add_new_resources(menu);
            }
        });
        if !is_open {
            menu.leaf(
                (icon("open_file"), "editor.assets.open"),
                self.entry(only, |own, folders| {
                    own.open(&folders[0]);
                }),
            );
        }
        menu.cross_line();
        if self.can_paste() {
            menu.leaf(
                (icon("paste"), "editor.assets.paste"),
                self.entry(only, |own, folders| own.paste_into(&folders[0])),
            );
        }
        if folder.exists() {
            menu.leaf(
                (icon("folder"), "ldlib.gui.tips.open_folder"),
                self.entry(only, |own, folders| own.show_outside(&folders[0])),
            );
        }
        menu.leaf(
            "editor.assets.refresh",
            self.entry(&[], |own, _| own.refresh()),
        );
        self.add_provider_entries(&mut menu, &folder);
        if on.is_some() && !self.roots.contains(&folder) {
            menu.cross_line();
            let is_ours = !self.is_fixed(&folder);
            if is_ours {
                menu.leaf(
                    "ldlib.gui.editor.menu.rename",
                    self.entry(only, |own, folders| {
                        own.rename(&folders[0]);
                    }),
                );
            }
            self.add_copy_entries(&mut menu, only, is_ours);
            if is_ours {
                self.add_remove_entry(&mut menu, only);
            }
        }
        self.add_look(&mut menu);
        menu
    }

    /// `createFileMenu` — for one file, with what its kind of resource or type of project has to add.
    fn file_menu(&self, file: &Path) -> MenuBuilder {
        let mut menu = MenuBuilder::default();
        let file = file.to_owned();
        let only = std::slice::from_ref(&file);
        self.add_path_entry(&mut menu, only);
        let open = || self.entry(only, |own, files| own.activate(&files[0]));
        let resource = self.resource(&file);
        let project = self.host.project_type(&file);
        match (&resource, project) {
            (Some((actions, path)), _) if actions.can_open(path) => {
                let name = if actions.provider.is_writable(path) {
                    "ldlib.gui.editor.menu.edit"
                } else {
                    "ldlib.gui.editor.menu.view"
                };
                menu.leaf((icon("edit_file"), name), open());
            }
            (None, Some(project)) => {
                menu.leaf((icon("open_file"), "ldlib.gui.editor.menu.open"), open());
                project.append_file_menu(&file, &mut menu);
            }
            _ => {}
        }
        let is_ours = !self.is_fixed(&file);
        if is_ours {
            menu.leaf(
                "ldlib.gui.editor.menu.rename",
                self.entry(only, |own, files| {
                    own.rename(&files[0]);
                }),
            );
        }
        menu.cross_line();
        self.add_copy_entries(&mut menu, only, is_ours);
        if self.files.is_packed(&file) {
            menu.leaf(
                (icon("edit_file"), "editor.assets.override"),
                self.entry(only, |own, files| {
                    match override_packed(&own.files, &files[0]) {
                        Ok(()) => own.on_files_changed(),
                        Err(_) => own.complain(FAILED),
                    }
                }),
            );
        }
        if resource.is_some() {
            menu.leaf(
                "editor.assets.duplicate",
                self.entry(only, |own, files| own.duplicate(files)),
            );
        }
        if is_ours {
            self.add_remove_entry(&mut menu, only);
        }
        menu.cross_line();
        self.add_place_entry(&mut menu, &file);
        if let Some((actions, path)) = &resource {
            actions.add_kind_entries(&mut menu, path);
        }
        self.add_look(&mut menu);
        menu
    }

    /// `createMultiSelectionMenu`.
    fn selection_menu(&self, files: &[PathBuf]) -> MenuBuilder {
        let mut menu = MenuBuilder::default();
        self.add_path_entry(&mut menu, files);
        menu.cross_line();
        let is_ours = !files.iter().any(|file| self.is_fixed(file));
        self.add_copy_entries(&mut menu, files, is_ours);
        menu.leaf(
            "editor.assets.duplicate",
            self.entry(files, |own, files| own.duplicate(files)),
        );
        if is_ours {
            self.add_remove_entry(&mut menu, files);
        }
        self.add_look(&mut menu);
        menu
    }

    /// `createSearchResultMenu` — leads to what was found. What can be done to it is for its own folder.
    fn result_menu(&self, on: Option<&Path>) -> MenuBuilder {
        let mut menu = MenuBuilder::default();
        let selected = self.selected();
        match on {
            Some(file) if selected.len() > 1 && selected.iter().any(|own| own == file) => {
                self.add_path_entry(&mut menu, &selected);
            }
            Some(file) => {
                let file = file.to_owned();
                let only = std::slice::from_ref(&file);
                let is_folder = is_folder(&self.files, &file);
                if is_folder {
                    menu.leaf(
                        (icon("open_file"), "editor.assets.open"),
                        self.entry(only, |own, files| {
                            own.open(&files[0]);
                        }),
                    );
                }
                menu.leaf(
                    (icon("folder"), "editor.assets.show_in_folder"),
                    self.entry(only, |own, files| {
                        own.reveal(&files[0]);
                    }),
                );
                self.add_path_entry(&mut menu, only);
                self.add_place_entry(&mut menu, &file);
                if is_folder {
                    self.add_provider_entries(&mut menu, &file);
                }
            }
            None => {}
        }
        menu.cross_line();
        menu.leaf(
            "editor.assets.refresh",
            self.entry(&[], |own, _| own.refresh()),
        );
        self.add_look(&mut menu);
        menu
    }

    /// `createDropMenu` — for files from outside: they can be copied as they are, or read by a kind of
    /// resource that can.
    pub fn drop_menu(&self, files: &[PathBuf], folder: &Path) -> MenuBuilder {
        let mut menu = MenuBuilder::default();
        let Some(own) = self.own.get() else {
            return menu;
        };
        let name = self.translated("editor.assets.drop_copy", &[&name_of(folder)]);
        let (dropped, to) = (files.to_vec(), folder.to_owned());
        let copy = weakly(&own, move |own: &Self, ()| own.copy_in(&dropped, &to));
        menu.leaf((icon("copy"), literal(&name).as_str()), move || copy(()));
        if folder != self.folder() {
            return menu;
        }
        for library in self.resources().iter() {
            let kind = &library.kind;
            let fitting = files.iter().filter(|file| kind.can_import(file));
            let fitting: Vec<_> = fitting.cloned().collect();
            if fitting.is_empty() || !self.actions(library).provider.can_add() {
                continue;
            }
            let name = self.translated(&kind.name, &[]);
            let name = self.translated("editor.assets.drop_import", &[&name]);
            let library = Rc::clone(library);
            let import = weakly(&own, move |own: &Self, ()| own.import(&library, &fitting));
            let key = (kind.icon.clone(), &*literal(&name));
            menu.leaf(key, move || import(()));
        }
        menu
    }

    /// `createSortMenu`.
    pub fn sort_menu(&self) -> MenuBuilder {
        let mut menu = MenuBuilder::default();
        if let Some(own) = self.own.get() {
            let filter = self.filter();
            let now = (filter.sort, filter.is_ascending);
            let set = weakly(&own, |own: &Self, (sort, is_ascending)| {
                own.set_filter(AssetFilter {
                    sort,
                    is_ascending,
                    ..own.filter()
                });
            });
            sort_entries(&mut menu, SortBy::ALL, now, set);
        }
        menu
    }

    /// `createFilterMenu` — the kinds of resources, to be turned on and off. With none picked all are shown,
    /// and all are marked.
    pub fn filter_menu(&self) -> MenuBuilder {
        let mut menu = MenuBuilder::default();
        let Some(own) = self.own.get() else {
            return menu;
        };
        let entry = |kind: Option<String>| {
            let toggle = weakly(&own, move |own: &Self, ()| {
                let mut filter = own.filter();
                match &kind {
                    Some(kind) => filter.toggle_kind(kind),
                    None => filter.kinds.clear(),
                }
                own.set_filter(filter);
                own.mark_filter_menu();
            });
            move || toggle(())
        };
        let mark = |kind: Option<&str>| self.filter_mark(kind);
        menu.leaf((mark(None), "editor.assets.filter_all"), entry(None));
        menu.cross_line();
        for library in self.resources().iter() {
            let name = &library.kind.name;
            menu.leaf((mark(Some(name)), name.as_str()), entry(Some(name.clone())));
        }
        menu
    }

    fn filter_mark(&self, kind: Option<&str>) -> Texture {
        let kinds = self.filter().kinds;
        match kind {
            None if kinds.is_empty() => icon("check_sprite"),
            None => Texture::default(),
            Some(kind) if kinds.is_empty() || kinds.contains(kind) => icon("checkbox_marked"),
            Some(_) => icon("checkbox_blank"),
        }
    }

    /// Opens [`Self::filter_menu`], and has it stay while things are picked in it.
    pub(super) fn open_filter_menu(&self, at: Vec2) {
        let menu = open_menu(&self.kit, &self.grid, self.filter_menu(), at);
        let Some(menu) = menu else {
            return;
        };
        if let Some(menu) = menu.widget::<Menu>() {
            menu.set_close_on_pick(false);
        }
        self.filter_menu.replace(menu.downgrade());
    }

    /// The marks in the menu that is open are those of when it was made.
    fn mark_filter_menu(&self) {
        let menu = self.filter_menu.borrow().upgrade();
        let Some(menu) = menu.as_ref().and_then(UIElement::widget::<Menu>) else {
            return;
        };
        let resources = self.resources();
        for (node, row) in menu.entries() {
            if let MenuKey::Entry { name, .. } = node.key() {
                let kind = resources.get(name).map(|_| name.as_str());
                let mark = mark_of(row);
                mark.style().set_background(self.filter_mark(kind));
            }
        }
    }

    // ---- parts of menus ----

    /// `appendViewOptions`.
    fn add_look(&self, menu: &mut MenuBuilder) {
        menu.cross_line();
        if let Some(own) = self.own.get() {
            add_view_options(menu, &own, self.look(), Self::set_look);
        }
    }

    fn add_path_entry(&self, menu: &mut MenuBuilder, files: &[PathBuf]) {
        menu.leaf(
            "ldlib.gui.editor.menu.copy_path",
            self.entry(files, |own, files| {
                let paths: Vec<_> = files.iter().map(|file| own.path_text(file)).collect();
                own.kit.game.set_clipboard(&paths.join("\n"));
            }),
        );
    }

    /// `copyablePathOf` — what a project calls a resource, and where any other file is.
    fn path_text(&self, file: &Path) -> String {
        let library = self.library_of(file);
        let path = library.and_then(|_| ResourcePath::of_file(&self.files.mounts, file));
        path.map_or_else(|| file.display().to_string(), |path| path.to_string())
    }

    fn add_copy_entries(&self, menu: &mut MenuBuilder, files: &[PathBuf], is_ours: bool) {
        menu.leaf(
            (icon("copy"), "ldlib.gui.editor.menu.copy"),
            self.entry(files, |own, files| own.copy(files, false)),
        );
        if is_ours {
            menu.leaf(
                (icon("cut"), "editor.assets.cut"),
                self.entry(files, |own, files| own.copy(files, true)),
            );
        }
    }

    fn add_remove_entry(&self, menu: &mut MenuBuilder, files: &[PathBuf]) {
        menu.leaf(
            (icon("remove_file"), "ldlib.gui.editor.menu.remove"),
            self.entry(files, |own, files| {
                own.delete(files);
            }),
        );
    }

    /// Shows the folder a file is in outside of the game.
    fn add_place_entry(&self, menu: &mut MenuBuilder, file: &Path) {
        let folder = file.parent().filter(|folder| folder.exists());
        if let Some(folder) = folder {
            let folder = folder.to_owned();
            menu.leaf(
                (icon("open_file"), "ldlib.gui.tips.open_folder"),
                self.entry(&[folder], |own, folders| own.show_outside(&folders[0])),
            );
        }
    }

    /// `appendAddProviderMenu` — offers a folder to every kind that does not have it among its providers.
    fn add_provider_entries(&self, menu: &mut MenuBuilder, folder: &Path) {
        let Some(own) = self.own.get() else {
            return;
        };
        let resources = self.resources();
        let without = resources
            .iter()
            .filter(|own| own.provider_of(folder).is_none());
        let without: Vec<_> = without.cloned().collect();
        if without.is_empty() {
            return;
        }
        menu.branch((icon("resource"), "editor.assets.add_provider"), |menu| {
            for library in without {
                let key = (library.kind.icon.clone(), library.kind.name.clone());
                let folder = folder.to_owned();
                let add = weakly(&own, move |own: &Self, ()| {
                    // The settings may not be written. It is there until the game ends all the same.
                    let _ = library.add_folder(&folder);
                    own.behaviors.poll();
                    own.show_hits_or_folder();
                });
                menu.leaf((key.0, key.1.as_str()), move || add(()));
            }
        });
    }

    /// `buildCreateResourceMenu` — a branch for every kind that something new can be made of.
    fn add_new_resources(&self, menu: &mut MenuBuilder) {
        let Some(own) = self.own.get() else {
            return;
        };
        for library in self.resources().iter() {
            let kind = &library.kind;
            let actions = self.actions(library);
            if kind.presets.is_empty() || !actions.provider.can_add() {
                continue;
            }
            menu.branch((kind.icon.clone(), kind.name.as_str()), |menu| {
                let added = weakly(&own, |own: &Self, path: ResourcePath| own.show_new(&path));
                actions.add_presets(menu, move |path| added(path.clone()));
            });
        }
    }

    /// Shows a resource that was just made in the open folder.
    fn show_new(&self, path: &ResourcePath) {
        self.refresh();
        if let Some(file) = path.file(&self.files.mounts) {
            self.select(&file);
        }
    }

    // ---- what they do ----

    /// Shows a folder in the system's own window. One that is not there yet is made, and one that is only in
    /// a pack is nowhere to be shown.
    pub(super) fn show_outside(&self, folder: &Path) {
        if !self.files.is_packed(folder) && fs::create_dir_all(folder).is_ok() {
            self.kit.game.open_folder(folder);
        }
    }

    /// `copyToClipboard` — puts files on the clipboard, by their paths for anybody else. Nothing happens when
    /// some are to be cut that have to stay.
    pub fn copy(&self, files: &[PathBuf], is_cut: bool) {
        if files.is_empty() || is_cut && files.iter().any(|file| self.is_fixed(file)) {
            return;
        }
        let paths: Vec<_> = files
            .iter()
            .map(|file| file.display().to_string())
            .collect();
        let text = paths.join("\n");
        self.kit.game.set_clipboard(&text);
        self.copied.replace(Some(Copied {
            files: files.to_vec(),
            is_cut,
            text,
        }));
    }

    /// Whether the last thing on the clipboard are files from here.
    pub(super) fn can_paste(&self) -> bool {
        let copied = self.copied.borrow();
        copied
            .as_ref()
            .is_some_and(|own| own.text == self.kit.game.clipboard())
    }

    /// `pasteInto`.
    pub fn paste_into(&self, folder: &Path) {
        if !self.can_paste() {
            return;
        }
        let Some(copied) = self.copied.take() else {
            return;
        };
        let mut has_failed = false;
        for file in &copied.files {
            let done = if copied.is_cut {
                // It may have become somebody's meanwhile.
                if !self.can_move(file, folder) {
                    continue;
                }
                self.move_one(file, folder)
            } else {
                copy_into(&self.files, file, folder)
            };
            has_failed |= done.is_err();
        }
        if !copied.is_cut {
            self.copied.replace(Some(copied));
        }
        self.on_files_changed();
        if has_failed {
            self.complain(FAILED);
        }
    }

    /// `duplicateEntries` — makes a copy of each beside it.
    pub fn duplicate(&self, files: &[PathBuf]) {
        let mut has_failed = false;
        for file in files {
            let resource = self.resource(file);
            let resource = resource.filter(|(actions, _)| actions.provider.can_add());
            has_failed |= match (resource, file.parent()) {
                (Some((actions, path)), _) => actions.duplicate(&[path]).is_empty(),
                (None, Some(folder)) => copy_into(&self.files, file, folder).is_err(),
                (None, None) => true,
            };
        }
        self.on_files_changed();
        if has_failed {
            self.complain(FAILED);
        }
    }

    /// `deleteEntries` and `confirmDelete` — asks, and deletes files that are ours to delete. Those that are
    /// resources can be brought back. False when there is nothing to ask about.
    pub fn delete(&self, files: &[PathBuf]) -> bool {
        if self.is_searching() {
            return false;
        }
        let ours = files
            .iter()
            .filter(|file| file.exists() && !self.is_fixed(file));
        let ours: Vec<_> = ours.cloned().collect();
        let mut resources = Vec::new();
        let mut others = Vec::new();
        for file in &ours {
            match self.resource(file) {
                // One that cannot be read could not be brought back, and is only a file.
                Some((actions, path))
                    if actions.provider.is_writable(&path)
                        && actions.provider.get(&path).is_some() =>
                {
                    resources.push((actions, path));
                }
                _ => others.push(file.clone()),
            }
        }
        let Some(own) = self.own.get().filter(|_| !ours.is_empty()) else {
            return false;
        };
        let question = match (&others[..], &resources[..]) {
            // It says that this cannot be undone.
            ([file], []) => {
                self.translated("ldlib.gui.file_dialog.delete.confirm", &[&name_of(file)])
            }
            ([], [_]) => self.translated("editor.remove.confirm", &[]),
            ([], several) => self.translated("editor.remove.confirm_multiple", &[&several.len()]),
            _ => {
                let key = "ldlib.gui.file_dialog.delete.confirm_multiple";
                self.translated(key, &[&ours.len()])
            }
        };
        let delete_all = weakly(&own, move |own: &Self, is_sure: bool| {
            if !is_sure {
                return;
            }
            // All of one kind at once, so that they come back at once.
            let mut left = resources.clone();
            while let Some((actions, _)) = left.first().cloned() {
                let is_same = |(other, _): &mut (ResourceActions, ResourcePath)| {
                    Rc::ptr_eq(&other.library, &actions.library)
                };
                let same: Vec<_> = left.extract_if(.., is_same).collect();
                let paths: Vec<_> = same.into_iter().map(|(_, path)| path).collect();
                actions.remove(&paths);
            }
            let has_failed = others.iter().filter(|file| !delete(file)).count() > 0;
            own.on_files_changed();
            if has_failed {
                own.complain(FAILED);
            }
        });
        let title = "ldlib.gui.file_dialog.delete";
        let question = Text::literal(question);
        self.show(&Dialog::check(&self.kit, title, question, delete_all))
    }

    /// `renameEntry` — has the user write another name, in the cell of the file or, for one without, in a
    /// dialog. False for one that has to stay as it is.
    pub fn rename(&self, file: &Path) -> bool {
        let (Some(own), Some(grid)) = (self.own.get(), self.grid()) else {
            return false;
        };
        if self.is_searching() || self.is_fixed(file) {
            return false;
        }
        let file = file.to_owned();
        let Some(item) = grid.item(&file) else {
            // A folder of the tree.
            let initial = name_of(&file);
            let named = weakly(&own, move |own: &Self, name: String| {
                own.rename_to(&file, &name);
            });
            return self.ask_name("ldlib.gui.file_dialog.rename", &initial, named);
        };
        if let Some((actions, path)) = self.resource(&file) {
            let named = weakly(&own, move |own: &Self, name: String| {
                if let Some(path) = actions.rename(&path, &name) {
                    own.show_new(&path);
                }
            });
            let key = file;
            return grid.rename(&key, &item.name, is_name_char, move |name| {
                named(name.to_owned());
            });
        }
        let key = file.clone();
        let named = weakly(&own, move |own: &Self, name: String| {
            own.rename_to(&file, &name);
        });
        let can_type = |c: char| is_valid_name(&format!("a{c}a"));
        grid.rename(&key, &name_of(&key), can_type, move |name| {
            named(name.to_owned());
        })
    }

    /// Renames a file that is only that. The name has to be free.
    fn rename_to(&self, file: &Path, name: &str) {
        if name == name_of(file) || name.is_empty() {
            return;
        }
        let renamed = file.with_file_name(name);
        let error = if !is_valid_name(name) {
            Some(INVALID_NAME)
        } else if !is_same_file(file, &renamed) && is_taken(&self.files, &renamed) {
            Some(NAME_EXISTS)
        } else {
            fs::rename(file, &renamed).err().map(|_| FAILED)
        };
        match error {
            Some(error) => self.complain(error),
            None => {
                self.relocate(file, &renamed);
                self.on_files_changed();
                self.select(&renamed);
            }
        }
    }

    /// `promptName`.
    fn ask_name(&self, title: &str, initial: &str, named: impl Fn(String) + 'static) -> bool {
        let result = move |name: &str| named(name.trim().to_owned());
        self.show(&Dialog::text(
            &self.kit,
            title,
            initial,
            is_valid_name,
            result,
        ))
    }

    /// `promptNewFolder`.
    fn ask_new_folder(&self, folder: &Path) {
        let Some(own) = self.own.get() else {
            return;
        };
        let folder = folder.to_owned();
        let named = weakly(&own, move |own: &Self, name: String| {
            let made = folder.join(&name);
            let error = if !is_valid_name(&name) {
                Some(INVALID_NAME)
            } else if is_taken(&own.files, &made) {
                Some(NAME_EXISTS)
            } else {
                fs::create_dir_all(&made).err().map(|_| FAILED)
            };
            match error {
                Some(error) => own.complain(error),
                None => {
                    own.on_files_changed();
                    own.select(&made);
                }
            }
        });
        self.ask_name("ldlib.gui.file_dialog.new_folder", "", named);
    }

    /// `moveFiles` — moves those into a folder that can be. It can be taken back, to where each was.
    pub fn move_files(&self, files: &[PathBuf], folder: &Path) {
        let moved = files.iter().filter(|file| self.can_move(file, folder));
        let moved: Vec<_> = moved.cloned().collect();
        let Some(own) = self.own.get().filter(|_| !moved.is_empty()) else {
            return;
        };
        // Where each is now, and where it was at first. That is only known once it was moved, for a name may
        // be taken by then, there as well as here.
        let homes: Vec<_> = moved
            .iter()
            .map(|file| (file.clone(), file.clone()))
            .collect();
        let homes = Rc::new(RefCell::new(homes));
        let away = Rc::new(RefCell::new(Vec::new()));
        let (from, to, folder) = (Rc::clone(&homes), Rc::clone(&away), folder.to_owned());
        let execute = weakly(&own, move |own: &Self, ()| {
            own.shift(&from, &to, |own, now, _| {
                let can = own.can_move(now, &folder);
                can.then(|| own.move_one(now, &folder).ok()).flatten()
            });
        });
        let undo = weakly(&own, move |own: &Self, ()| {
            own.shift(&away, &homes, |own, now, home| {
                let back = move_back(&own.files, now, home).ok()?;
                own.relocate(now, &back);
                Some(back)
            });
        });
        let action = EditAction::of(move || execute(()), move || undo(()));
        self.host.push_history("editor.assets.move", action);
    }

    /// Moves files that are at one end of a move to the other. Those that cannot be stay in the list they are
    /// in, and that is said.
    fn shift(
        &self,
        from: &RefCell<Vec<Moved>>,
        to: &RefCell<Vec<Moved>>,
        run: impl Fn(&Self, &Path, &Path) -> Option<PathBuf>,
    ) {
        for (now, home) in from.take() {
            match run(self, &now, &home) {
                Some(there) => to.borrow_mut().push((there, home)),
                None => from.borrow_mut().push((now, home)),
            }
        }
        self.on_files_changed();
        if !from.borrow().is_empty() {
            self.complain(FAILED);
        }
    }

    fn move_one(&self, file: &Path, folder: &Path) -> io::Result<PathBuf> {
        let there = move_into(&self.files, file, folder)?;
        self.relocate(file, &there);
        Ok(there)
    }

    /// Tells whatever is open on a file, or on one in a folder, where that is now.
    fn relocate(&self, from: &Path, to: &Path) {
        for library in self.resources().iter() {
            library.relocate(from, to);
        }
    }

    // ---- files from outside ----

    /// `onFilesDropped` — asks what should become of them.
    pub(super) fn on_files_dropped(&self, event: &mut UIEvent) {
        event.stop_propagation();
        let files = event.dropped_files.iter().filter(|file| file.is_file());
        let files: Vec<_> = files.cloned().collect();
        if files.is_empty() {
            let (title, info) = (
                "editor.resource.import_failed",
                "editor.assets.drop_no_files",
            );
            self.show(&Dialog::notice(&self.kit, title, info));
            return;
        }
        let place = self.drop_place(&event.target);
        let (folder, light) = place.unwrap_or_else(|| (self.folder(), self.grid.clone()));
        flash(&self.kit, &light);
        open_menu(
            &self.kit,
            &self.grid,
            self.drop_menu(&files, &folder),
            event.position,
        );
    }

    /// `copyFilesInto`.
    fn copy_in(&self, files: &[PathBuf], folder: &Path) {
        let failed = files
            .iter()
            .filter(|file| copy_into(&self.files, file, folder).is_err());
        let has_failed = failed.count() > 0;
        self.on_files_changed();
        if has_failed {
            self.complain(FAILED);
        }
    }

    fn import(&self, library: &Rc<ResourceLibrary>, files: &[PathBuf]) {
        let Some(own) = self.own.get() else {
            return;
        };
        let actions = self.actions(library);
        let imported = weakly(&own, move |own: &Self, (name, value): (String, _)| {
            if let Some(path) = actions.add(value, &name) {
                own.show_new(&path);
            }
        });
        import_files(
            &self.kit,
            &self.grid,
            &library.kind,
            &library.files,
            files.to_vec(),
            Rc::new(move |name, value| imported((name.to_owned(), value))),
        );
    }
}
