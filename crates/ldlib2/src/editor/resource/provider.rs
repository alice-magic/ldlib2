//! `IResourceProvider`, `ResourceProvider`, `BuiltinResourceProvider` and `FileResourceProvider` — where
//! some resources of one kind are.
//!
//! # Two places, and not a trait
//!
//! An interface with 20 methods, a base class and two subclasses in Java, and nobody else implements it:
//! mods that bring resources make a `BuiltinResourceProvider` with another name. What the two do
//! differently is where a value comes from. So it is one struct, [`Provider`], that has a folder or has
//! none.
//!
//! `canRemove`, `canRename` and `canEdit` are the same question in both, [`Provider::is_writable`].
//! `canCopy` is always yes, for a copy goes somewhere else.
//!
//! # The file system
//!
//! [`AssetFiles`] is enough of one, over [`FileUtility`](crate::utils::files::FileUtility): it lists a
//! folder with the time and the size of everything in it, and says where a file is read from. Nobody has
//! to supply a listing. A test makes a folder.
//!
//! # What is kept, and when it goes stale
//!
//! [`Provider::refresh`] lists the folder and reads nothing. A file is read when somebody asks for it, and
//! kept until the listing has another time or size for it. One that cannot be read is broken until then,
//! and not tried again at every frame.
//!
//! # What was dropped
//!
//! - `release`, `keep` and `isReleased`, and the weak references under them. They let a game unload the
//!   models of a level that resources hold. A [`Value`] holds no model: that is made from it, by the game.
//! - The locks, and the maps that are replaced whole. In Java a worker reads resources while the game
//!   lists them. A UI is on one thread, and what goes to another is a value.
//!
//! # Deviations
//!
//! - A folder's resources are in the order of their names, and not in that of the disk.
//! - Taking back a removal works where a mod's file shows again. In Java only that of a renaming does.
//! - Undoing and doing again leave alone what somebody else has put at a path since. Java writes over it, or
//!   deletes it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use serde_json::{Value, json};

use super::kind::ResourceKind;
use super::path::{FILE, ResourcePath};
use crate::gui::ui::elements::file_dialog::{canonical, name_of};
use crate::gui::ui::elements::skin::icon;
use crate::gui::ui::elements::text::Text;
use crate::gui::ui::style::values::Texture;
use crate::utils::assets::{AssetFiles, is_same, normalize};
use crate::utils::files::DirEntry;
use crate::utils::text::Localization;

/// `resourcesLastModified`, and what else tells one version of a file from another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// `lastModified`.
    pub modified: SystemTime,
    /// In bytes.
    pub size: u64,
    /// `isReadOnly` — only a mod or a resource pack has it.
    pub is_packed: bool,
}

impl Stamp {
    fn of(entry: &DirEntry, is_packed: bool) -> Self {
        Self {
            modified: entry.last_modified,
            size: entry.size,
            is_packed,
        }
    }

    /// Of a file of one's own that was just written.
    pub(super) fn read(file: &Path) -> io::Result<Self> {
        let data = fs::metadata(file)?;
        Ok(Self {
            modified: data.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            size: data.len(),
            is_packed: false,
        })
    }
}

/// What is known of a resource.
#[derive(Clone)]
enum Content {
    Unread,
    Read(Rc<Value>),
    Broken,
}

struct Slot {
    content: Content,
    /// Of its file, if it is in one.
    stamp: Option<Stamp>,
}

/// `IResourceProvider` — some resources of a kind, in the code or in a folder.
pub struct Provider {
    kind: Rc<ResourceKind>,
    files: Rc<AssetFiles>,
    name: RefCell<String>,
    /// `resourceLocation`, normalized.
    folder: Option<PathBuf>,
    order: RefCell<Vec<ResourcePath>>,
    slots: RefCell<HashMap<ResourcePath, Slot>>,
    version: Cell<u64>,
}

impl Provider {
    fn new(
        kind: &Rc<ResourceKind>,
        files: &Rc<AssetFiles>,
        name: &str,
        folder: Option<PathBuf>,
    ) -> Self {
        Self {
            kind: Rc::clone(kind),
            files: Rc::clone(files),
            name: RefCell::new(name.to_owned()),
            folder,
            order: RefCell::default(),
            slots: RefCell::default(),
            version: Cell::new(0),
        }
    }

    /// `new BuiltinResourceProvider(name)`, with nothing in it until [`Self::register`].
    pub fn built_in(kind: &Rc<ResourceKind>, files: &Rc<AssetFiles>, name: &str) -> Rc<Self> {
        Rc::new(Self::new(kind, files, name, None))
    }

    /// `new FileResourceProvider(folder)`, called as the folder is. The folder need not be there, and is
    /// made for the first resource in it.
    pub fn folder(kind: &Rc<ResourceKind>, files: &Rc<AssetFiles>, folder: &Path) -> Rc<Self> {
        let folder = normalize(&files.mounts.game().join(folder));
        let name = name_of(&folder);
        let provider = Self::new(kind, files, &name, Some(folder));
        provider.refresh();
        Rc::new(provider)
    }

    // ---- what it is ----

    /// `getResourceInstance().resource`.
    pub fn kind(&self) -> &Rc<ResourceKind> {
        &self.kind
    }

    /// `getName`.
    pub fn name(&self) -> String {
        self.name.borrow().clone()
    }

    /// `setName`.
    pub fn set_name(&self, name: &str) {
        self.name.replace(name.to_owned());
    }

    /// `getDisplayName` — translated for the few that have a translation, and else the name as it is.
    pub fn shown_name(&self, lang: &Localization) -> Text {
        let key = format!("ldlib.gui.editor.resource.provider.{}", self.name.borrow());
        if lang.exists(&key) {
            key.as_str().into()
        } else {
            Text::literal(self.name())
        }
    }

    /// `getType().getIcon()`.
    pub fn icon(&self) -> Texture {
        icon(if self.folder.is_some() {
            "file"
        } else {
            "resource"
        })
    }

    /// `resourceLocation` — the folder it is, if it is one.
    pub fn directory(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// `isSameDirectory` — whether it is that folder, however it is spelled.
    pub fn is_folder(&self, folder: &Path) -> bool {
        let own = self.folder.as_ref();
        own.is_some_and(|own| is_same(&self.files.mounts.game().join(folder), own))
    }

    /// `supportAdd` — whether something can be put in it.
    pub fn can_add(&self) -> bool {
        self.folder.is_some()
    }

    /// Another number whenever something in it changed.
    pub fn version(&self) -> u64 {
        self.version.get()
    }

    fn touch(&self) {
        self.version.set(self.version.get() + 1);
    }

    // ---- what is in it ----

    /// `iterator`, for the keys — everything in it that is not known to be broken. Reads nothing.
    pub fn paths(&self) -> Vec<ResourcePath> {
        let order = self.order.borrow();
        order
            .iter()
            .filter(|path| self.has(path))
            .cloned()
            .collect()
    }

    /// `hasResource`. Without reading it: a file is taken for what its name says, until it is known not to
    /// be.
    pub fn has(&self, path: &ResourcePath) -> bool {
        let slots = self.slots.borrow();
        let slot = slots.get(path);
        slot.is_some_and(|slot| !matches!(slot.content, Content::Broken))
    }

    /// `getResource` — reads it, if nobody has before.
    pub fn get(&self, path: &ResourcePath) -> Option<Rc<Value>> {
        match self.slots.borrow().get(path)?.content.clone() {
            Content::Read(value) => return Some(value),
            Content::Broken => return None,
            Content::Unread => {}
        }
        let file = path.file(&self.files.mounts);
        let file = file.and_then(|file| self.files.locate(&file));
        // Java logs why not. Here it shows, for whoever displays files marks it.
        let value = file
            .and_then(|file| self.kind.load(&file).ok())
            .map(Rc::new);
        let content = value.clone().map_or(Content::Broken, Content::Read);
        if let Some(slot) = self.slots.borrow_mut().get_mut(path) {
            slot.content = content;
        }
        if value.is_none() {
            self.touch();
        }
        value
    }

    /// When its file was written and how large it is, as of the last [`Self::refresh`].
    pub fn stamp(&self, path: &ResourcePath) -> Option<Stamp> {
        self.slots.borrow().get(path)?.stamp
    }

    /// `getResourceName` — what it is called in here.
    pub fn name_of<'p>(&self, path: &'p ResourcePath) -> &'p str {
        let whole = path.path();
        match path {
            ResourcePath::BuiltIn(_) => {
                let own = whole.strip_prefix(self.name.borrow().as_str());
                let own = own.and_then(|rest| rest.strip_prefix(':'));
                own.unwrap_or(whole)
            }
            ResourcePath::File(_) => {
                let file = whole.rsplit('/').next().unwrap_or(whole);
                self.kind.name_in(file).unwrap_or(file)
            }
        }
    }

    /// `createSubPath` — what one called `name` has for a path. `None` when it could not be in here:
    /// `a/b` would be in another folder.
    pub fn path_for(&self, name: &str) -> Option<ResourcePath> {
        match &self.folder {
            None => Some(ResourcePath::BuiltIn(format!(
                "{}:{name}",
                self.name.borrow()
            ))),
            Some(folder) => {
                let file = folder.join(format!("{name}{}", self.kind.suffix()));
                let path = ResourcePath::of_file(&self.files.mounts, &file)?;
                self.file_of(&path).map(|_| path)
            }
        }
    }

    /// The first of `name`, `name_1` and so on that nothing here has, and that `is_taken` does not say yes
    /// to. `numbered` says how the later ones are spelled.
    pub fn free_path(
        &self,
        name: &str,
        numbered: impl Fn(&str, usize) -> String,
        is_taken: impl Fn(&ResourcePath) -> bool,
    ) -> Option<ResourcePath> {
        let mut path = self.path_for(name)?;
        let mut count = 0;
        // Not only what can be read: a broken file is not to be written over either.
        while self.is_there(&path) || is_taken(&path) {
            count += 1;
            path = self.path_for(&numbered(name, count))?;
        }
        Some(path)
    }

    /// Whether there is something at `path`, if only since a moment ago.
    fn is_there(&self, path: &ResourcePath) -> bool {
        let is_file = |file: PathBuf| self.files.locate(&file).is_some();
        self.slots.borrow().contains_key(path) || self.file_of(path).is_some_and(is_file)
    }

    /// `supportResourcePath` — the file of something that is directly in this folder.
    pub fn file_of(&self, path: &ResourcePath) -> Option<PathBuf> {
        let file = path.file(&self.files.mounts)?;
        let is_here = is_same(file.parent()?, self.folder.as_ref()?);
        let is_own = self.kind.name_in(file.file_name()?.to_str()?).is_some();
        (is_here && is_own).then_some(file)
    }

    // ---- changing it ----

    /// `canRemove`, `canRename` and `canEdit` — whether it is ours to change: in a folder, and not only in
    /// the packs under that.
    pub fn is_writable(&self, path: &ResourcePath) -> bool {
        let is_packed = self.stamp(path).is_some_and(|stamp| stamp.is_packed);
        self.folder.is_some() && !is_packed
    }

    /// `BuiltinResourceProvider.addResource` — puts a value into one that is no folder. False for a folder,
    /// and when it is not of this kind.
    pub fn register(&self, name: &str, value: &Value) -> bool {
        let value = (self.kind.read)(value).filter(|_| self.folder.is_none());
        let Some((value, path)) = value.zip(self.path_for(name)) else {
            return false;
        };
        self.put(&path, value, None);
        true
    }

    fn put(&self, path: &ResourcePath, value: Value, stamp: Option<Stamp>) {
        let content = Content::Read(Rc::new(value));
        let slot = Slot { content, stamp };
        let before = self.slots.borrow_mut().insert(path.clone(), slot);
        if before.is_none() {
            let mut order = self.order.borrow_mut();
            order.push(path.clone());
            if self.folder.is_some() {
                order.sort_by_cached_key(in_order);
            }
        }
        self.touch();
    }

    /// `addResource` — writes a resource, over the one that is there or as a new one.
    ///
    /// # Errors
    ///
    /// When it is not of this kind, not in this folder, only in a pack, or cannot be written. Nothing has
    /// changed then.
    pub fn set(&self, path: &ResourcePath, value: Value) -> io::Result<()> {
        let is_packed = |file: PathBuf| self.files.is_packed(&file);
        if self.file_of(path).is_none_or(is_packed) {
            return Err(ErrorKind::PermissionDenied.into());
        }
        self.write(path, value)
    }

    fn write(&self, path: &ResourcePath, value: Value) -> io::Result<()> {
        let file = self.file_of(path).ok_or(ErrorKind::PermissionDenied)?;
        self.kind.save(&file, &value)?;
        self.put(path, value, Some(Stamp::read(&file)?));
        Ok(())
    }

    /// `restoreResource` — puts a resource where there is none, for doing something again or taking it back.
    /// Over that of a pack, too, for that shows again once one's own is gone.
    ///
    /// # Errors
    ///
    /// Those of [`Self::set`], but for the pack; and when somebody has put another file there since.
    pub fn restore(&self, path: &ResourcePath, value: Value) -> io::Result<()> {
        let file = self.file_of(path).ok_or(ErrorKind::PermissionDenied)?;
        if file.exists() || file.is_symlink() {
            return Err(ErrorKind::AlreadyExists.into());
        }
        self.write(path, value)
    }

    /// Removes what [`Self::restore`] or [`Self::set`] put there, for the same two reasons.
    ///
    /// # Errors
    ///
    /// Those of [`Self::remove`], and when it is something else by now.
    pub fn take_back(&self, path: &ResourcePath, value: &Value) -> io::Result<()> {
        let file = self.file_of(path).ok_or(ErrorKind::PermissionDenied)?;
        // By way of the text, which may have fewer digits than a number.
        let saved: Value = serde_json::from_str(&value.to_string())?;
        if (self.kind.read)(&saved) != Some(self.kind.load(&file)?) {
            return Err(ErrorKind::AlreadyExists.into());
        }
        self.remove(path)
    }

    /// `removeResource`. What a pack has at the same path shows with the next [`Self::refresh`].
    ///
    /// # Errors
    ///
    /// When it is not ours to remove, not there, or stays where it is.
    pub fn remove(&self, path: &ResourcePath) -> io::Result<()> {
        let file = self.file_of(path).ok_or(ErrorKind::PermissionDenied)?;
        fs::remove_file(file)?;
        self.slots.borrow_mut().remove(path);
        self.order.borrow_mut().retain(|other| other != path);
        self.touch();
        Ok(())
    }

    /// `moveResource` — gives the file of a resource another name. What was read of it is kept.
    ///
    /// # Errors
    ///
    /// When it is not ours to rename, or there is another at `to`.
    pub fn rename(&self, from: &ResourcePath, to: &ResourcePath) -> io::Result<()> {
        let files = self.file_of(from).zip(self.file_of(to));
        let (old, new) = files
            .filter(|_| self.is_writable(from))
            .ok_or(ErrorKind::PermissionDenied)?;
        if (new.exists() || new.is_symlink()) && !is_same_file(&old, &new) {
            return Err(ErrorKind::AlreadyExists.into());
        }
        fs::rename(old, new)?;
        let slot = self.slots.borrow_mut().remove(from);
        if let Some(slot) = slot {
            self.slots.borrow_mut().insert(to.clone(), slot);
        }
        let mut order = self.order.borrow_mut();
        order.retain(|path| path != from && path != to);
        order.push(to.clone());
        order.sort_by_cached_key(in_order);
        drop(order);
        self.touch();
        Ok(())
    }

    /// `checkAndUpdateResourceProvider` — looks at the folder again. True when something in it is another.
    pub fn refresh(&self) -> bool {
        let Some(folder) = &self.folder else {
            return false;
        };
        let listed = self.files.list(folder).into_iter().filter_map(|listed| {
            let name = listed.entry.path.file_name()?.to_str()?;
            let is_own = listed.entry.is_file && self.kind.name_in(name).is_some();
            let path = ResourcePath::of_file(&self.files.mounts, &listed.entry.path);
            let stamp = Stamp::of(&listed.entry, listed.packed);
            path.filter(|_| is_own).map(|path| (path, stamp))
        });
        let listed: Vec<_> = listed.collect();
        let mut slots = self.slots.borrow_mut();
        let is_known = |(path, stamp): &(ResourcePath, Stamp)| {
            let slot: Option<&Slot> = slots.get(path);
            slot.is_some_and(|slot| slot.stamp == Some(*stamp))
        };
        if listed.len() == slots.len() && listed.iter().all(is_known) {
            return false;
        }
        let mut before = std::mem::take(&mut *slots);
        for (path, stamp) in &listed {
            let known = before.remove(path);
            let known = known.filter(|slot| slot.stamp == Some(*stamp));
            let slot = known.unwrap_or(Slot {
                content: Content::Unread,
                stamp: Some(*stamp),
            });
            slots.insert(path.clone(), slot);
        }
        drop(slots);
        let mut order: Vec<_> = listed.into_iter().map(|(path, _)| path).collect();
        order.sort_by_cached_key(in_order);
        self.order.replace(order);
        self.touch();
        true
    }

    // ---- the settings ----

    /// `serializeNBT` — what the settings remember of a folder somebody added.
    pub fn saved(&self) -> Option<Value> {
        let folder = ResourcePath::of_file(&self.files.mounts, self.folder.as_ref()?)?;
        Some(json!({ "name": self.name(), "location": folder.path() }))
    }

    /// `fromNBT`. `None` when there is no folder in it.
    pub fn load(
        kind: &Rc<ResourceKind>,
        files: &Rc<AssetFiles>,
        saved: &Value,
    ) -> Option<Rc<Self>> {
        let location = saved.get("location")?.as_str()?;
        let folder = ResourcePath::new(FILE, location)?.file(&files.mounts)?;
        let provider = Self::folder(kind, files, &folder);
        if let Some(name) = saved.get("name").and_then(Value::as_str) {
            provider.set_name(name);
        }
        Some(provider)
    }
}

/// Whether two paths are two spellings of one file: where case does not matter, `a` and `A` are. A link and
/// what it leads to are not, for renaming one to the other would leave nothing but the link.
pub(in crate::editor) fn is_same_file(one: &Path, other: &Path) -> bool {
    !one.is_symlink() && !other.is_symlink() && canonical(one) == canonical(other)
}

/// By name, whatever its case.
fn in_order(path: &ResourcePath) -> (String, String) {
    (path.path().to_lowercase(), path.path().to_owned())
}

#[cfg(test)]
mod tests {
    use super::super::fixture::Folders;
    use super::*;
    use crate::editor::resource::path::BUILT_IN;

    fn names(provider: &Provider) -> Vec<String> {
        let paths = provider.paths();
        let names = paths.iter().map(|path| provider.name_of(path).to_owned());
        names.collect()
    }

    fn numbered(name: &str, count: usize) -> String {
        format!("{name}_{count}")
    }

    #[test]
    fn what_is_built_in_is_there_and_stays_as_it_is() {
        let folders = Folders::new("built-in");
        let kind = Rc::new(ResourceKind::colors());
        let provider = Provider::built_in(&kind, &folders.files, BUILT_IN);
        assert_eq!(provider.paths(), []);
        assert!(provider.register("red", &json!(1)) && provider.register("blue", &json!(2)));
        assert!(!provider.register("green", &json!("green")));
        assert_eq!(names(&provider), ["red", "blue"], "in the order they came");
        let red = provider.path_for("red").unwrap();
        assert_eq!(red.to_string(), "built-in(built-in:red)");
        assert_eq!(provider.get(&red).as_deref(), Some(&json!(1)));
        assert!(!provider.can_add() && !provider.is_writable(&red) && !provider.refresh());
        assert!(provider.set(&red, json!(3)).is_err() && provider.remove(&red).is_err());
        assert_eq!(provider.get(&red).as_deref(), Some(&json!(1)));
        assert_eq!(provider.saved(), None);
    }

    #[test]
    fn a_folder_is_read_when_it_is_asked() {
        let folders = Folders::new("lazy");
        folders.resource("things/b.color.json", "color", json!(2));
        folders.resource("things/A.color.json", "color", json!(1));
        folders.resource("things/wrong.color.json", "texture", json!("empty"));
        folders.write("things/broken.color.json", "{");
        folders.write("things/note.txt", "");
        folders.write("things/.color.json", "");
        folders.resource("things/deeper/c.color.json", "color", json!(3));
        let provider = folders.provider("things");
        assert_eq!(provider.name(), "things");
        assert_eq!(names(&provider), ["A", "b", "broken", "wrong"]);
        let path = |name: &str| provider.path_for(name).unwrap();
        assert_eq!(provider.get(&path("b")).as_deref(), Some(&json!(2)));

        // Those that turn out to be something else are not among them any more.
        let before = provider.version();
        assert_eq!(
            (provider.get(&path("broken")), provider.get(&path("wrong"))),
            (None, None)
        );
        assert_eq!(names(&provider), ["A", "b"]);
        assert!(provider.version() > before && !provider.refresh());
        assert_eq!(names(&provider), ["A", "b"], "nor are they tried again");
        folders.resource("things/broken.color.json", "color", json!(44));
        assert!(provider.refresh());
        assert_eq!(provider.get(&path("broken")).as_deref(), Some(&json!(44)));
        assert_eq!(provider.get(&path("c")), None);
        assert_eq!(provider.path_for("deeper/c"), None);
        assert_eq!(provider.path_for("../c"), None);
    }

    #[test]
    fn what_changes_outside_is_seen_and_the_rest_is_kept() {
        let folders = Folders::new("outside");
        folders.resource("things/a.color.json", "color", json!(1));
        folders.resource("things/b.color.json", "color", json!(2));
        let provider = folders.provider("things");
        let path = |name: &str| provider.path_for(name).unwrap();
        let kept = provider.get(&path("a")).unwrap();
        assert!(!provider.refresh());
        folders.resource("things/b.color.json", "color", json!(12_345));
        assert!(provider.refresh());
        assert_eq!(provider.get(&path("b")).as_deref(), Some(&json!(12_345)));
        assert!(Rc::ptr_eq(&kept, &provider.get(&path("a")).unwrap()));
        fs::remove_file(folders.path("things/a.color.json")).unwrap();
        assert!(provider.refresh());
        assert_eq!(names(&provider), ["b"]);
        fs::remove_dir_all(folders.path("things")).unwrap();
        assert!(provider.refresh() && provider.paths().is_empty());
    }

    #[test]
    fn a_resource_is_written_and_removed() {
        let folders = Folders::new("written");
        let provider = folders.provider("new/things");
        assert_eq!(provider.paths(), [], "there is no such folder yet");
        let red = provider.path_for("red").unwrap();
        provider.set(&red, json!(1)).unwrap();
        assert!(folders.path("new/things/red.color.json").is_file());
        assert!(!provider.refresh(), "that was us");
        // Another has it from the file.
        let other = folders.provider("new/things");
        assert_eq!(other.get(&red).as_deref(), Some(&json!(1)));
        assert!(provider.set(&red, json!("red")).is_err());
        let elsewhere = ResourcePath::parse("file(./red.color.json)").unwrap();
        assert!(provider.set(&elsewhere, json!(1)).is_err());
        assert_eq!(provider.get(&red).as_deref(), Some(&json!(1)));

        let free = |name: &str| provider.free_path(name, numbered, |_| false).unwrap();
        assert_eq!(provider.name_of(&free("red")), "red_1");
        folders.write("new/things/red_1.color.json", "{");
        assert_eq!(
            provider.name_of(&free("red")),
            "red_2",
            "even before it was listed"
        );
        assert_eq!(provider.name_of(&free("green")), "green");
        let is_red = |path: &ResourcePath| path.path().contains("green.");
        let path = provider.free_path("green", numbered, is_red).unwrap();
        assert_eq!(provider.name_of(&path), "green_1");

        provider.remove(&red).unwrap();
        assert_eq!((provider.get(&red), provider.has(&red)), (None, false));
        assert!(provider.remove(&red).is_err());
    }

    #[test]
    fn what_a_pack_has_is_read_and_not_written() {
        let folders = Folders::with_pack("packed", &["color"]);
        folders.resource("pack/demo/colors/red.color.json", "color", json!(1));
        let files = folders.packed();
        let kind = Rc::new(ResourceKind::colors());
        let folder = files.mounts.directory_of("demo").unwrap().join("colors");
        let provider = Provider::folder(&kind, &files, &folder);
        let red = provider.path_for("red").unwrap();
        assert_eq!(provider.get(&red).as_deref(), Some(&json!(1)));
        assert!(!provider.is_writable(&red) && provider.can_add());
        assert!(provider.set(&red, json!(2)).is_err() && provider.remove(&red).is_err());

        // One's own lies over it, until it is taken away.
        provider.restore(&red, json!(2)).unwrap();
        assert!(provider.restore(&red, json!(3)).is_err(), "there is one");
        assert!(
            provider.take_back(&red, &json!(3)).is_err(),
            "nor is it that"
        );
        assert!(provider.is_writable(&red) && !provider.refresh());
        assert_eq!(provider.get(&red).as_deref(), Some(&json!(2)));
        provider.take_back(&red, &json!(2)).unwrap();
        assert!(provider.refresh());
        assert_eq!(provider.get(&red).as_deref(), Some(&json!(1)));
        assert!(!provider.is_writable(&red));
    }

    /// Makes a link, where the system lets anybody do that.
    fn link(to: &Path, at: &Path) -> bool {
        #[cfg(windows)]
        return std::os::windows::fs::symlink_file(to, at).is_ok();
        #[cfg(unix)]
        return std::os::unix::fs::symlink(to, at).is_ok();
        #[cfg(not(any(windows, unix)))]
        return false;
    }

    #[test]
    fn a_link_does_not_take_the_place_of_what_it_leads_to() {
        let folders = Folders::new("links");
        folders.resource("things/b.color.json", "color", json!(2));
        let (a, b) = (
            folders.path("things/a.color.json"),
            folders.path("things/b.color.json"),
        );
        assert!(is_same_file(&b, &b) && !is_same_file(&a, &b));
        if !link(&b, &a) {
            return;
        }
        assert!(!is_same_file(&a, &b) && !is_same_file(&b, &a));
        let provider = folders.provider("things");
        let path = |name: &str| provider.path_for(name).unwrap();
        assert!(provider.rename(&path("a"), &path("b")).is_err());
        assert!(provider.rename(&path("b"), &path("a")).is_err());
        assert!(provider.restore(&path("a"), json!(3)).is_err());
        assert_eq!(provider.kind().load(&b).unwrap(), json!(2));
        provider.remove(&path("a")).unwrap();
        assert!(b.is_file());
    }

    #[test]
    fn a_folder_is_remembered_by_where_it_is_in_the_game() {
        let folders = Folders::new("remembered");
        folders.resource("things/a.color.json", "color", json!(1));
        let provider = folders.provider("things");
        provider.set_name("Mine");
        let saved = provider.saved().unwrap();
        assert_eq!(saved, json!({ "name": "Mine", "location": "./things" }));
        let kind = provider.kind();
        let loaded = Provider::load(kind, &folders.files, &saved).unwrap();
        assert_eq!(
            (loaded.name(), names(&loaded)),
            ("Mine".to_owned(), names(&provider))
        );
        assert!(loaded.is_folder(Path::new("things/../things")));
        assert!(!loaded.is_folder(Path::new("other")));
        for broken in [
            json!({}),
            json!({ "location": 1 }),
            json!({ "location": "./../x" }),
        ] {
            assert!(Provider::load(kind, &folders.files, &broken).is_none());
        }
        let mut lang = Localization::default();
        let key = "ldlib.gui.editor.resource.provider.Mine".to_owned();
        assert_eq!(provider.shown_name(&lang), Text::literal("Mine"));
        lang.append([(key.clone(), "Meins".to_owned())]);
        assert_eq!(provider.shown_name(&lang), key.as_str().into());
    }
}
