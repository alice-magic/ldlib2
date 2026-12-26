//! `ResourceInstance`, `DirectFileResourceProvider`, `PackFileResourceProvider`, `Resources` and
//! `ResourceGroup` — all resources of a kind there are, and all kinds an editor has.
//!
//! # Finding one
//!
//! Java asks four places in turn: the providers it lists, those it does not, the file a path names, and
//! the packs. The last two are classes of their own. Neither is a provider, for they list nothing, and
//! they differ in where they look. [`AssetFiles::locate`] looks in both, so the two are one step here:
//! [`ResourceLibrary::get`] reads the file that is named, wherever it is. It looks at the file's time
//! again every half a second, as Java does.
//!
//! The caches in front of all that are gone. A provider keeps what it read, and that is one lookup away.
//! So nothing has to be cleared, which in Java is most of what there is to do after a change.
//!
//! # What was dropped
//!
//! - `EditorResourceEvent.LoadBuiltin`. Whoever makes a library adds to it: [`ResourceLibrary::add`].
//! - `PackResourceManager`, which clears those caches when the game reloads its packs. New packs are new
//!   [`AssetFiles`], and with them new libraries.
//! - `addUnlistedProvider` and `removeUnlistedProvider` as a pair. A library holds those weakly, so they
//!   are known for as long as somebody has them.
//! - `createSelectorDialog`, which is a widget: [`pick_resource`](super::pick_resource).
//!
//! # Deviations
//!
//! - A kind that is listed twice is refused, and that is not an exception.
//! - Settings are JSON, as all else that is saved. Those Java wrote are not read.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::kind::{DisplayMode, ResourceKind};
use super::path::{BUILT_IN, ResourcePath};
use super::provider::{Provider, Stamp};
use crate::utils::assets::{AssetFiles, relative};
use crate::utils::clock;
use crate::utils::files::FileUtility;

/// `REVALIDATE_MS` — how long the file of a resource nobody lists is taken to be what it was.
const TRUSTED_FOR: Duration = Duration::from_millis(500);
/// `MIN_UI_WIDTH` and `MAX_UI_WIDTH` — how large a cell can be made.
pub const CELL_WIDTHS: (i32, i32) = (10, 100);

/// `Resource.SortMode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortMode {
    /// `DEFAULT` — as the provider has them.
    #[default]
    Default,
    /// `NAME`.
    Name,
    /// `MODIFIED`.
    Modified,
    /// `SIZE`.
    Size,
}

impl SortMode {
    /// All of them, as the menu has them.
    pub const ALL: [Self; 4] = [Self::Default, Self::Name, Self::Modified, Self::Size];

    /// `fileBased` — whether it is about the file, so that it says nothing of what is built in.
    pub fn is_of_files(self) -> bool {
        matches!(self, Self::Modified | Self::Size)
    }

    /// Its translation key.
    pub fn key(self) -> &'static str {
        match self {
            Self::Default => "editor.resource.sort_default",
            Self::Name => "editor.resource.sort_name",
            Self::Modified => "editor.resource.sort_modified",
            Self::Size => "editor.resource.sort_size",
        }
    }
}

/// `displayMode`, `uiWidth`, `sortMode` and `sortAscending` — how the resources of a kind are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewSettings {
    /// Whether they are in a list.
    pub is_list: bool,
    /// How large a cell is.
    pub cell_width: i32,
    /// By what they are sorted.
    pub sort: SortMode,
    /// And which way.
    pub is_ascending: bool,
}

/// What was read for a path no provider has.
struct Loose {
    value: Option<Rc<Value>>,
    stamp: Option<Stamp>,
    checked: Instant,
}

/// A resource, and the provider that has it: `ResourceEntry`.
#[derive(Clone)]
pub struct ResourceEntry {
    /// `provider`.
    pub provider: Rc<Provider>,
    /// `path`.
    pub path: ResourcePath,
}

impl ResourceEntry {
    /// `getResourceName`.
    pub fn name(&self) -> &str {
        self.provider.name_of(&self.path)
    }

    /// `getResource`.
    pub fn value(&self) -> Option<Rc<Value>> {
        self.provider.get(&self.path)
    }
}

/// `ResourceInstance` — all resources of one kind, and how they are shown.
pub struct ResourceLibrary {
    /// `resource`.
    pub kind: Rc<ResourceKind>,
    /// Where files are.
    pub files: Rc<AssetFiles>,
    built_in: RefCell<Vec<Rc<Provider>>>,
    custom: RefCell<Vec<Rc<Provider>>>,
    unlisted: RefCell<Vec<Weak<Provider>>>,
    loose: RefCell<HashMap<ResourcePath, Loose>>,
    opened: RefCell<Vec<Weak<RefCell<ResourceEntry>>>>,
    view: Cell<ViewSettings>,
    version: Cell<u64>,
}

impl ResourceLibrary {
    /// `new ResourceInstance(resource)`, `loadResource` and `buildBuiltin` — with what is built in, the
    /// folder everybody has, those of the mounts and packs that hold some, and whatever the user added.
    pub fn new(kind: ResourceKind, files: &Rc<AssetFiles>) -> Rc<Self> {
        let kind = Rc::new(kind);
        let library = Self {
            view: Cell::new(ViewSettings {
                is_list: kind.display == DisplayMode::List,
                cell_width: kind.cell_width,
                sort: SortMode::default(),
                is_ascending: true,
            }),
            kind: Rc::clone(&kind),
            files: Rc::clone(files),
            built_in: RefCell::default(),
            custom: RefCell::default(),
            unlisted: RefCell::default(),
            loose: RefCell::default(),
            opened: RefCell::default(),
            version: Cell::new(0),
        };
        if !kind.built_in.is_empty() {
            let provider = Provider::built_in(&kind, files, BUILT_IN);
            for (name, value) in &kind.built_in {
                provider.register(name, value);
            }
            library.add(provider);
        }
        let suffix = kind.suffix();
        let global = library
            .own_folder()
            .map(|own| (own.join("global"), "global".to_owned()));
        let mounted = files.mounts.folders_holding(&suffix).into_iter();
        let mounted = mounted.map(|folder| (folder.directory, folder.name));
        let packed = files.packed_folders_holding(&suffix).into_iter();
        let packed = packed.filter_map(|place| {
            let folder = files.mounts.directory_of(&place.namespace)?;
            Some(if place.path.is_empty() {
                (folder, place.namespace)
            } else {
                let name = format!("{}/{}", place.namespace, place.path);
                (folder.join(place.path), name)
            })
        });
        for (folder, name) in global.into_iter().chain(mounted).chain(packed) {
            // The one everybody has may be in a pack, too.
            if library.provider_of(&folder).is_none() {
                let provider = Provider::folder(&kind, files, &folder);
                provider.set_name(&name);
                library.add(provider);
            }
        }
        library.load_settings();
        Rc::new(library)
    }

    /// `ldlib2/resources` in the assets folder.
    fn own_folder(&self) -> Option<PathBuf> {
        let own = self.files.mounts.directory_of("ldlib2")?;
        Some(own.join("resources"))
    }

    fn touch(&self) {
        self.version.set(self.version.get() + 1);
    }

    // ---- the providers ----

    /// `getBuiltinProviders` and `getCustomProviders`, one after the other.
    pub fn providers(&self) -> Vec<Rc<Provider>> {
        let built_in = self.built_in.borrow();
        built_in
            .iter()
            .chain(&*self.custom.borrow())
            .cloned()
            .collect()
    }

    /// How many of [`Self::providers`] are not the user's. They come first.
    pub fn built_in_count(&self) -> usize {
        self.built_in.borrow().len()
    }

    /// `getProvidersVersion` — another number whenever there is a provider more or less.
    pub fn version(&self) -> u64 {
        self.version.get()
    }

    /// `addBuiltinProvider` — adds one that is there whatever the user does, and is not saved.
    pub fn add(&self, provider: Rc<Provider>) {
        self.built_in.borrow_mut().push(provider);
        self.touch();
    }

    /// `addCustomProvider`, and what `addFileProvider` of the asset browser checks — has a folder among the
    /// providers from now on. `None` when it is one already.
    ///
    /// # Errors
    ///
    /// When the settings cannot be written. It is there all the same, for as long as the library is.
    pub fn add_folder(&self, folder: &Path) -> io::Result<Option<Rc<Provider>>> {
        if self.provider_of(folder).is_some() {
            return Ok(None);
        }
        let provider = Provider::folder(&self.kind, &self.files, folder);
        self.custom.borrow_mut().push(Rc::clone(&provider));
        self.touch();
        self.save_settings()?;
        Ok(Some(provider))
    }

    /// Whether the user added it, and can take it away.
    pub fn is_custom(&self, provider: &Rc<Provider>) -> bool {
        let custom = self.custom.borrow();
        custom.iter().any(|other| Rc::ptr_eq(other, provider))
    }

    /// `removeCustomProvider`. Its folder stays as it is. False when it is not the user's.
    ///
    /// # Errors
    ///
    /// When the settings cannot be written.
    pub fn remove(&self, provider: &Rc<Provider>) -> io::Result<bool> {
        if !self.is_custom(provider) {
            return Ok(false);
        }
        let mut custom = self.custom.borrow_mut();
        custom.retain(|other| !Rc::ptr_eq(other, provider));
        drop(custom);
        self.touch();
        self.save_settings()?;
        Ok(true)
    }

    /// `findFileProvider` — the provider that is this folder.
    pub fn provider_of(&self, folder: &Path) -> Option<Rc<Provider>> {
        let mut providers = self.providers().into_iter();
        providers.find(|provider| provider.is_folder(folder))
    }

    /// `listWritableProviders` — those a resource can be copied to.
    pub fn writable(&self) -> Vec<Rc<Provider>> {
        let mut providers = self.providers();
        providers.retain(|provider| provider.can_add());
        providers
    }

    /// `addUnlistedProvider` — makes one known that is not among the others, such as that of the folder the
    /// asset browser is in. What it has read is what everybody gets, for as long as it is there.
    pub fn know(&self, provider: &Rc<Provider>) {
        let mut unlisted = self.unlisted.borrow_mut();
        unlisted.retain(|other| other.strong_count() > 0);
        unlisted.push(Rc::downgrade(provider));
    }

    /// Every provider there is, listed or not.
    fn known(&self) -> impl Iterator<Item = Rc<Provider>> {
        let unlisted: Vec<_> = self
            .unlisted
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        self.providers().into_iter().chain(unlisted)
    }

    // ---- the resources ----

    /// `getResource` — from the first provider that has it, or else from the file it names.
    pub fn get(&self, path: &ResourcePath) -> Option<Rc<Value>> {
        self.get_at(path, clock::now())
    }

    /// [`Self::get`] at the time `now`.
    fn get_at(&self, path: &ResourcePath, now: Instant) -> Option<Rc<Value>> {
        // Asked for every texture in every frame, so nothing is collected on the way.
        let (built_in, custom) = (self.built_in.borrow(), self.custom.borrow());
        let mut listed = built_in.iter().chain(&*custom);
        let found = listed.find_map(|provider| provider.get(path));
        let found = found.or_else(|| {
            let unlisted = self.unlisted.borrow();
            let mut unlisted = unlisted.iter().filter_map(Weak::upgrade);
            unlisted.find_map(|provider| provider.get(path))
        });
        found.or_else(|| self.get_loose(path, now))
    }

    /// `DirectFileResourceProvider.getResource` and that of `PackFileResourceProvider`. Only for a file in
    /// the game or a namespace: a project that somebody sent does not get to name any other.
    fn get_loose(&self, path: &ResourcePath, now: Instant) -> Option<Rc<Value>> {
        let mut loose = self.loose.borrow_mut();
        if let Some(known) = loose.get(path)
            && now.saturating_duration_since(known.checked) < TRUSTED_FOR
        {
            return known.value.clone();
        }
        let file = self.loose_file(path)?;
        let file = self.files.locate(&file).filter(|file| file.is_file());
        let stamp = file.as_deref().and_then(|file| Stamp::read(file).ok());
        let known = loose.remove(path).filter(|known| known.stamp == stamp);
        let value = match known {
            Some(known) => known.value,
            None => file
                .and_then(|file| self.kind.load(&file).ok())
                .map(Rc::new),
        };
        let entry = Loose {
            value: value.clone(),
            stamp,
            checked: now,
        };
        loose.insert(path.clone(), entry);
        value
    }

    /// The file of a path that need not be in any provider.
    fn loose_file(&self, path: &ResourcePath) -> Option<PathBuf> {
        let file = path
            .file(&self.files.mounts)
            .filter(|_| path.is_portable())?;
        self.kind.name_in(file.file_name()?.to_str()?)?;
        Some(file)
    }

    /// `writeUnowned`, and `addResource` of whichever provider has it — writes a resource back to where it
    /// is, whoever lists that.
    ///
    /// # Errors
    ///
    /// When there is no file it could be in, that is not ours to write, or cannot be written.
    pub fn set(&self, path: &ResourcePath, value: Value) -> io::Result<()> {
        if let Some(provider) = self.known().find(|provider| provider.has(path)) {
            return provider.set(path, value);
        }
        let file = self.loose_file(path);
        let file = file.filter(|file| !self.files.is_packed(file));
        let file = file.ok_or(ErrorKind::PermissionDenied)?;
        self.kind.save(&file, &value)?;
        let entry = Loose {
            value: Some(Rc::new(value)),
            stamp: Stamp::read(&file).ok(),
            checked: clock::now(),
        };
        self.loose.borrow_mut().insert(path.clone(), entry);
        Ok(())
    }

    /// `listAllResourceEntries` — all there are in the providers it lists, in the order they are shown.
    pub fn entries(&self) -> Vec<ResourceEntry> {
        let providers = self.providers().into_iter();
        let entries = providers.flat_map(|provider| {
            let paths = provider.paths().into_iter();
            paths.map(move |path| ResourceEntry {
                provider: Rc::clone(&provider),
                path,
            })
        });
        entries.collect()
    }

    /// `findResourceEntry` — the first resource that is this value. Two that are alike cannot be told
    /// apart, for a value has no identity.
    pub fn find(&self, value: &Value) -> Option<ResourceEntry> {
        let mut entries = self.entries().into_iter();
        entries.find(|entry| entry.value().as_deref() == Some(value))
    }

    /// `clearCache`, and what the panels do now and then — looks at all folders again.
    pub fn refresh(&self) {
        self.loose.borrow_mut().clear();
        for provider in self.known() {
            provider.refresh();
        }
    }

    // ---- what is open ----

    /// Opens a resource for something that will still want to know it after it was renamed or moved.
    pub fn open(&self, provider: &Rc<Provider>, path: &ResourcePath) -> OpenResource {
        let entry = Rc::new(RefCell::new(ResourceEntry {
            provider: Rc::clone(provider),
            path: path.clone(),
        }));
        let mut opened = self.opened.borrow_mut();
        opened.retain(|other| other.strong_count() > 0);
        opened.push(Rc::downgrade(&entry));
        OpenResource(entry)
    }

    /// [`Self::open`], for whoever has nothing but a path, such as that of a subgraph in a graph. It is found
    /// where [`Self::get`] finds it. `None` when that is nowhere.
    pub fn open_path(&self, path: &ResourcePath) -> Option<OpenResource> {
        self.get(path)?;
        let provider = self.known().find(|provider| provider.has(path));
        let provider = provider.or_else(|| {
            let file = self.loose_file(path)?;
            let own = Provider::folder(&self.kind, &self.files, file.parent()?);
            self.know(&own);
            own.has(path).then_some(own)
        })?;
        Some(self.open(&provider, path))
    }

    /// `onResourceMoved` — tells whatever is open that it is somewhere else in its provider now.
    pub(super) fn moved(&self, from: &ResourcePath, to: &ResourcePath) {
        for entry in self.opened.borrow().iter().filter_map(Weak::upgrade) {
            let mut entry = entry.borrow_mut();
            if entry.path == *from {
                entry.path = to.clone();
            }
        }
    }

    /// The same for a file that was moved to another folder, or a folder with all that is in it. Those that
    /// are open are in another provider then.
    pub fn relocate(&self, from: &Path, to: &Path) {
        for entry in self.opened.borrow().iter().filter_map(Weak::upgrade) {
            let file = entry.borrow().path.file(&self.files.mounts);
            let way = file.as_deref().and_then(|file| relative(file, from));
            let Some(file) = way.map(|way| to.components().chain(way.components()).collect())
            else {
                continue;
            };
            let file: PathBuf = file;
            let path = ResourcePath::of_file(&self.files.mounts, &file);
            if let Some((folder, path)) = file.parent().zip(path) {
                let provider = self.provider_of(folder).unwrap_or_else(|| {
                    let own = Provider::folder(&self.kind, &self.files, folder);
                    self.know(&own);
                    own
                });
                provider.refresh();
                entry.replace(ResourceEntry { provider, path });
            }
        }
    }

    // ---- the settings ----

    /// How they are shown.
    pub fn view(&self) -> ViewSettings {
        self.view.get()
    }

    /// `setDisplayMode`, `setUiWidth(width, false)`, `setSortMode` and `setSortAscending`. In the file only
    /// after [`Self::save_settings`], so that a slider does not write it at every pixel.
    pub fn set_view(&self, view: ViewSettings) {
        let (least, most) = CELL_WIDTHS;
        self.view.set(ViewSettings {
            cell_width: view.cell_width.clamp(least, most),
            ..view
        });
    }

    fn settings_file(&self) -> Option<PathBuf> {
        let name = format!("{}.meta.json", self.kind.name);
        Some(self.own_folder()?.join(name))
    }

    /// `saveSettings`.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn save_settings(&self) -> io::Result<()> {
        let file = self.settings_file().ok_or(ErrorKind::NotFound)?;
        let custom = self.custom.borrow();
        let custom: Vec<_> = custom.iter().filter_map(|own| own.saved()).collect();
        let saved = json!({ "view": self.view.get(), "providers": custom });
        FileUtility::save_json(&file, &saved)
    }

    /// `deserializeNBT`. Whatever is not as it should be is left as it was.
    fn load_settings(&self) {
        let saved = self
            .settings_file()
            .map(|file| FileUtility::load_json(&file));
        let Some(Ok(saved)) = saved else {
            return;
        };
        let saved: Value = saved;
        if let Ok(view) = ViewSettings::deserialize(&saved["view"]) {
            self.set_view(view);
        }
        for provider in saved["providers"].as_array().into_iter().flatten() {
            let provider = Provider::load(&self.kind, &self.files, provider);
            // A mod's folder that somebody added by hand may be listed by itself since.
            let is_new = |provider: &Rc<Provider>| {
                let folder = provider.directory();
                folder.is_some_and(|folder| self.provider_of(folder).is_none())
            };
            if let Some(provider) = provider.filter(is_new) {
                self.custom.borrow_mut().push(provider);
                self.touch();
            }
        }
    }
}

/// An entry of `OPENED_VIEWS` — a resource something is open on. It follows the resource when that is renamed
/// or moved, so what is saved goes to where it is now.
#[derive(Clone)]
pub struct OpenResource(Rc<RefCell<ResourceEntry>>);

impl OpenResource {
    /// Where it is now, and which provider has it.
    pub fn entry(&self) -> ResourceEntry {
        self.0.borrow().clone()
    }

    /// Where it is now.
    pub fn path(&self) -> ResourcePath {
        self.0.borrow().path.clone()
    }

    /// What it is called now.
    pub fn name(&self) -> String {
        self.0.borrow().name().to_owned()
    }

    /// `setDynamicName` — the name, and that it is read-only if it is. Said in the tab: a view that loses
    /// edits without a word is worse than one that takes none.
    pub fn title(&self) -> String {
        let name = self.name();
        if self.is_writable() {
            name
        } else {
            format!("{name} (read-only)")
        }
    }

    /// `canEdit`.
    pub fn is_writable(&self) -> bool {
        let entry = self.0.borrow();
        entry.provider.is_writable(&entry.path)
    }

    /// What it is. `None` once it was removed.
    pub fn value(&self) -> Option<Rc<Value>> {
        self.0.borrow().value()
    }

    /// Writes it.
    ///
    /// # Errors
    ///
    /// Those of [`Provider::set`], and that it was removed. Saving does not bring it back.
    pub fn save(&self, value: Value) -> io::Result<()> {
        let ResourceEntry { provider, path } = self.entry();
        // Not by what was there when somebody last looked.
        if !provider.file_of(&path).is_some_and(|file| file.is_file()) {
            return Err(ErrorKind::NotFound.into());
        }
        provider.set(&path, value)
    }
}

/// `ResourceGroup` — kinds that share a tab. It is its id, and the first of that id says the name.
#[derive(Clone, Debug, Eq)]
pub struct ResourceGroup {
    /// `id`.
    pub id: String,
    /// `displayName`, a translation key.
    pub name: String,
}

impl PartialEq for ResourceGroup {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

/// `Resources` and its builder — the kinds an editor has, in the order they are listed, and the group each
/// is in. The groups are the project's to say.
#[derive(Clone, Default)]
pub struct Resources(Vec<(Rc<ResourceLibrary>, Option<ResourceGroup>)>);

impl Resources {
    /// `add`. False when there is one of that name.
    pub fn add(&mut self, library: &Rc<ResourceLibrary>) -> bool {
        self.append(library, None)
    }

    /// `group`. The tab of a group is where its first kind is.
    pub fn add_to(&mut self, group: &ResourceGroup, library: &Rc<ResourceLibrary>) -> bool {
        self.append(library, Some(group.clone()))
    }

    fn append(&mut self, library: &Rc<ResourceLibrary>, group: Option<ResourceGroup>) -> bool {
        let is_new = self.get(&library.kind.name).is_none();
        if is_new {
            self.0.push((Rc::clone(library), group));
        }
        is_new
    }

    /// `resources`.
    pub fn iter(&self) -> impl Iterator<Item = &Rc<ResourceLibrary>> {
        self.0.iter().map(|(library, _)| library)
    }

    /// The one of that name.
    pub fn get(&self, name: &str) -> Option<&Rc<ResourceLibrary>> {
        self.iter().find(|library| library.kind.name == name)
    }

    /// `getGroup`. `None` for one with a tab of its own.
    pub fn group_of(&self, name: &str) -> Option<&ResourceGroup> {
        let own = self.0.iter().find(|(library, _)| library.kind.name == name);
        own?.1.as_ref()
    }

    /// `resourceOf` — the kind a file is of, by the longest suffix that fits.
    pub fn of_file(&self, file_name: &str) -> Option<&Rc<ResourceLibrary>> {
        let fitting = self
            .iter()
            .filter(|own| own.kind.name_in(file_name).is_some());
        fitting.max_by_key(|own| own.kind.name.len())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::fixture::Folders;
    use super::*;
    use crate::editor::resource::kind::Editing;
    use crate::gui::ui::style::values::Texture;

    const GLOBAL: &str = "ldlib2/assets/ldlib2/resources/global";

    fn names(library: &ResourceLibrary) -> Vec<String> {
        library.providers().iter().map(|own| own.name()).collect()
    }

    #[test]
    fn a_library_has_what_is_built_in_and_the_folder_for_all() {
        let folders = Folders::new("library");
        folders.resource(&format!("{GLOBAL}/mine.color.json"), "color", json!(5));
        let library = ResourceLibrary::new(ResourceKind::colors(), &folders.files);
        assert_eq!(names(&library), ["built-in", "global"]);
        assert_eq!(library.built_in_count(), 2);
        assert_eq!(library.entries().len(), 41);
        assert_eq!(library.entries()[40].name(), "mine");
        let writable = library.writable();
        assert_eq!(
            (writable.len(), writable[0].name()),
            (1, "global".to_owned())
        );
        let white = ResourcePath::parse("built-in(white)").unwrap();
        assert_eq!(library.get(&white).as_deref(), Some(&json!(-1)));
        let found = library.find(&json!(5)).unwrap();
        assert_eq!(found.path.path(), format!("./{GLOBAL}/mine.color.json"));
        assert!(library.find(&json!(6)).is_none());

        let empty = ResourceKind::new("empty", Texture::default(), Editing::View);
        let library = ResourceLibrary::new(empty, &folders.files);
        assert_eq!(
            (names(&library), library.entries().len()),
            (vec!["global".to_owned()], 0)
        );
    }

    #[test]
    fn mods_and_packs_have_folders_of_their_own() {
        let folders = Folders::with_pack("mods", &["color"]);
        folders.resource("pack/demo/colors/a.color.json", "color", json!(1));
        folders.resource("pack/demo/b.color.json", "color", json!(2));
        folders.resource("source/ui/c.color.json", "color", json!(3));
        let mut files = (*folders.packed()).clone();
        files
            .mounts
            .mount("mine", &folders.path("source"), "Mine")
            .unwrap();
        let library = ResourceLibrary::new(ResourceKind::colors(), &Rc::new(files));
        assert_eq!(
            names(&library),
            ["built-in", "global", "Mine/ui", "demo", "demo/colors"]
        );
        // By its location a pack's is found whoever lists it.
        for (path, value) in [
            ("file(assets/demo/colors/a.color.json)", 1),
            ("file(./ldlib2/assets/demo/colors/a.color.json)", 1),
            ("file(./ldlib2/assets/mine/ui/c.color.json)", 3),
        ] {
            let path = ResourcePath::parse(path).unwrap();
            assert_eq!(library.get(&path).as_deref(), Some(&json!(value)), "{path}");
        }
    }

    #[test]
    fn a_file_nobody_lists_is_read_by_its_name_and_only_in_the_game() {
        let folders = Folders::new("loose");
        folders.resource("game/deep/a.color.json", "color", json!(1));
        folders.resource("secret/b.color.json", "color", json!(2));
        folders.write("game/deep/note.txt", "");
        let game = folders.files_in("game");
        let library = ResourceLibrary::new(ResourceKind::colors(), &game);
        let path = |text: &str| ResourcePath::new("file", text).unwrap();
        let a = path("./deep/a.color.json");
        let now = Instant::now();
        assert_eq!(library.get_at(&a, now).as_deref(), Some(&json!(1)));
        for other in [
            "./../secret/b.color.json",
            "./deep/note.txt",
            "./deep/no.color.json",
        ] {
            assert_eq!(library.get_at(&path(other), now), None, "{other}");
        }
        let secret = folders.path("secret/b.color.json");
        let secret = ResourcePath::of_file(&game.mounts, &secret).unwrap();
        assert_eq!(library.get(&secret), None);
        assert!(library.set(&secret, json!(3)).is_err());

        // A file is not asked about at every frame.
        folders.resource("game/deep/a.color.json", "color", json!(1_000));
        let soon = now + TRUSTED_FOR / 2;
        assert_eq!(library.get_at(&a, soon).as_deref(), Some(&json!(1)));
        let later = now + TRUSTED_FOR * 2;
        assert_eq!(library.get_at(&a, later).as_deref(), Some(&json!(1_000)));
        fs::remove_file(folders.path("game/deep/a.color.json")).unwrap();
        assert_eq!(library.get_at(&a, later + TRUSTED_FOR), None);

        library.set(&a, json!(7)).unwrap();
        assert_eq!(library.get(&a).as_deref(), Some(&json!(7)));
        assert!(library.set(&a, json!("seven")).is_err());
        assert!(library.set(&path("./deep/note.txt"), json!(7)).is_err());
    }

    #[test]
    fn an_unlisted_provider_is_known_while_somebody_has_it() {
        let folders = Folders::new("unlisted");
        folders.resource("things/a.color.json", "color", json!(1));
        let library = ResourceLibrary::new(ResourceKind::colors(), &folders.files);
        let provider = Provider::folder(&library.kind, &folders.files, Path::new("things"));
        library.know(&provider);
        assert_eq!(library.providers().len(), 2);
        let a = provider.path_for("a").unwrap();
        assert!(Rc::ptr_eq(
            &library.get(&a).unwrap(),
            &provider.get(&a).unwrap()
        ));
        library.set(&a, json!(2)).unwrap();
        assert_eq!(provider.get(&a).as_deref(), Some(&json!(2)));
        let weak = Rc::downgrade(&provider);
        drop(provider);
        assert!(weak.upgrade().is_none());
        assert_eq!(library.get(&a).as_deref(), Some(&json!(2)), "from the file");
    }

    #[test]
    fn what_the_user_set_and_added_is_there_the_next_time() {
        let folders = Folders::new("settings");
        folders.resource("things/a.color.json", "color", json!(1));
        let library = ResourceLibrary::new(ResourceKind::colors(), &folders.files);
        let version = library.version();
        let added = library.add_folder(Path::new("things")).unwrap().unwrap();
        assert!(library.version() > version && library.is_custom(&added));
        assert!(
            library
                .add_folder(&folders.path("things"))
                .unwrap()
                .is_none()
        );
        let view = ViewSettings {
            is_list: false,
            cell_width: 1_000,
            sort: SortMode::Size,
            is_ascending: false,
        };
        library.set_view(view);
        library.save_settings().unwrap();

        let again = ResourceLibrary::new(ResourceKind::colors(), &folders.files);
        assert_eq!(names(&again), ["built-in", "global", "things"]);
        let expected = ViewSettings {
            cell_width: 100,
            ..view
        };
        assert_eq!(again.view(), expected);
        let provider = again.provider_of(Path::new("things")).unwrap();
        assert!(again.remove(&provider).unwrap() && !again.remove(&provider).unwrap());
        assert!(
            !again.remove(&again.providers()[1]).unwrap(),
            "that is for all"
        );
        assert!(folders.path("things/a.color.json").is_file());
        let again = ResourceLibrary::new(ResourceKind::colors(), &folders.files);
        assert_eq!(names(&again), ["built-in", "global"]);

        let file = folders.path("ldlib2/assets/ldlib2/resources/color.meta.json");
        for broken in ["", "[]", r#"{ "view": 1, "providers": [{}, 2] }"#] {
            fs::write(&file, broken).unwrap();
            let again = ResourceLibrary::new(ResourceKind::colors(), &folders.files);
            assert_eq!((names(&again).len(), again.view().cell_width), (2, 15));
        }
    }

    #[test]
    fn what_is_open_goes_along() {
        let folders = Folders::new("open");
        folders.resource("things/a.color.json", "color", json!(1));
        let library = ResourceLibrary::new(ResourceKind::colors(), &folders.files);
        let things = library.add_folder(Path::new("things")).unwrap().unwrap();
        let (a, b) = (things.path_for("a").unwrap(), things.path_for("b").unwrap());
        let open = library.open(&things, &a);
        assert_eq!(
            (open.name(), open.title()),
            ("a".to_owned(), "a".to_owned())
        );
        things.set(&b, json!(2)).unwrap();
        things.remove(&a).unwrap();
        assert!(
            open.save(json!(3)).is_err(),
            "it is gone, and stays that way"
        );
        library.moved(&a, &b);
        assert_eq!(
            (open.path(), open.value().as_deref()),
            (b.clone(), Some(&json!(2)))
        );
        open.save(json!(3)).unwrap();
        assert_eq!(library.get(&b).as_deref(), Some(&json!(3)));
        // Into another folder, and with the folder it is in.
        folders.write("other/note.txt", "");
        fs::rename(folders.path("things"), folders.path("other/things")).unwrap();
        assert!(open.save(json!(4)).is_err(), "not where it was");
        library.relocate(&folders.path("things"), &folders.path("other/things"));
        assert_eq!(open.path().path(), "./other/things/b.color.json");
        open.save(json!(4)).unwrap();
        let file = folders.path("other/things/b.color.json");
        let to = folders.path("other/c.color.json");
        fs::rename(&file, &to).unwrap();
        library.relocate(&file, &to);
        assert_eq!(
            (open.name(), open.value().as_deref()),
            ("c".to_owned(), Some(&json!(4)))
        );
        library.relocate(&file, &folders.path("nowhere"));
        assert_eq!(open.name(), "c", "that was another");
        let white = ResourcePath::parse("built-in(white)").unwrap();
        let open = library.open(&library.providers()[0], &white);
        assert_eq!(open.title(), "white (read-only)");
        assert!(open.save(json!(3)).is_err());
    }

    #[test]
    fn a_file_is_of_the_kind_with_the_longest_name() {
        let folders = Folders::new("kinds");
        let library = |name: &str| {
            let kind = ResourceKind::new(name, Texture::default(), Editing::View);
            ResourceLibrary::new(kind, &folders.files)
        };
        let (graph, both, other) = (library("graph"), library("test.graph"), library("graph"));
        let group = |name: &str| ResourceGroup {
            id: "graphs".to_owned(),
            name: name.to_owned(),
        };
        let mut resources = Resources::default();
        assert!(resources.add(&graph) && resources.add_to(&group("Graphs"), &both));
        assert!(!resources.add(&other), "listed twice");
        let of = |name: &str| resources.of_file(name).map(|own| own.kind.name.as_str());
        assert_eq!(of("a.graph.json"), Some("graph"));
        assert_eq!(of("a.test.graph.json"), Some("test.graph"));
        assert_eq!((of("a.json"), of(".graph.json")), (None, None));
        assert_eq!(resources.group_of("graph"), None);
        assert_eq!(resources.group_of("test.graph"), Some(&group("other")));
        assert_eq!(resources.iter().count(), 2);
    }
}
