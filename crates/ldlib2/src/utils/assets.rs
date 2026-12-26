//! `utils.AssetFiles`, `utils.AssetMounts`, `utils.PackAssets`, `utils.ResourceHelper` and
//! `utils.CustomResourcePack` — where a namespace's files are, in layers.
//!
//! A namespace has a folder of its own, which is written to, and under it whatever the mods and
//! resource packs ship, which is only read. A path is read from the topmost layer holding it. That
//! rule is the whole of the five classes, and it needs no game: a layer is a folder with a folder
//! per namespace in it.
//!
//! # What each class became
//!
//! - **`AssetMounts`** is [`AssetMounts`]: the game directory, and a map from namespace to [`Mount`].
//!   The lookup rule is the mount if there is one, and `ldlib2/assets/<namespace>/` if not. The map
//!   alone would not do, because spelling a reference and refusing an overlap both need the game
//!   directory. It is a value, not a static, for the reason `LDLib2.RANDOM` became an argument.
//! - **`PackAssets`** is [`PackAssets`]: a directory walk over a list of [`AssetLayer`]s, topmost
//!   first. The Java asks two sources in turn, the `ResourceManager` for resource packs and then the
//!   mods' jars by hand. With no `ResourceManager` both are folders in one list, and the caller
//!   decides the order. That is also all `ResourceHelper.packsTopFirst` did.
//! - **`CustomResourcePack`** collapses. It shows the game's `ldlib2/` folder to Minecraft as a pack,
//!   and here that folder is the top layer already. The one thing it adds to its superclass is a
//!   made-up `pack.mcmeta`, which is [`pack_metadata`].
//! - **`ResourceHelper`** is [`AssetFiles::find`], [`AssetFiles::texture_exists`] and
//!   [`AssetFiles::model_exists`]. `getResourceManager` has nothing to return.
//! - **`AssetFiles`** is [`AssetFiles`], which holds the other two.
//!
//! # What collapsed in `AssetFiles`
//!
//! A file in a jar is not a `java.io.File`, so the Java needs its own version of every question one
//! can ask a file. A file in a layer here is an ordinary file, so [`AssetFiles::locate`] says where it
//! is and `std::fs` answers the rest:
//!
//! | Java | Rust |
//! |---|---|
//! | `exists(f)` | `locate(f).is_some()` |
//! | `isFile(f)`, `isDirectory(f)`, `length(f)`, `lastModified(f)` | the same question, asked of `locate(f)` |
//! | `open(f)`, `readNbt(f)` | `File::open`, or [`FileUtility::load_json`], of `locate(f)` |
//! | `isReadOnly(f)` | [`AssetFiles::is_packed`], which is what it calls |
//!
//! `PackAssets.generation` goes with `lastModified`: it is a stand-in for the time a jar's file does
//! not usefully have. When the packs change, the caller builds a new [`PackAssets`].
//!
//! # What was dropped
//!
//! - Reading inside a jar. That takes a zip reader, which this crate does not depend on. The caller
//!   unpacks a jar's `assets` folder and passes that.
//! - The fallback from a pack's `assets/` to its `data/`. A pack with both is two layers.
//! - `AssetMounts.init` reads `-Dldlib2.assets.<namespace>=<folder>` from the JVM. The caller reads
//!   its own configuration and calls [`AssetMounts::mount`], which does the checking. It also makes
//!   the folder if it wants one: a mount on a missing folder is a mount with nothing in it. The
//!   warning about files the mount leaves unread went with it, there being no log to write it to.
//! - `Mount.contains` is [`AssetMounts::containing`], which every caller goes through.
//! - `AssetMounts.version`, and the walk it kept fresh. [`AssetMounts::folders_holding`] walks every
//!   time, so it sees files made since; keep the answer rather than asking every frame.
//!
//! # Deviations
//!
//! - One rule, [`is_file_path`], decides which paths the layers answer for. The Java has three: what
//!   vanilla refuses, what leaves the namespace, and what a disk cannot hold, the last only for
//!   listings. So a file the listing leaves out cannot be opened by name either.
//! - Every layer is listed. The Java lists the jars only, and a file just a resource pack adds is
//!   found but not shown. A name that is no resource path can be overridden like any other.
//! - Where one layer has a file and another a folder of the same name, the topmost decides. In the
//!   Java the folder wins.
//! - [`AssetMounts::resolve`] answers for every namespace, not only mounted ones, and refuses a
//!   reference that climbs out of its namespace. The Java hands out the file outside.
//! - A linked folder is not walked into, so a link to its own parent cannot loop. `PackAssets` does
//!   the same; `AssetMounts` follows links until the system gives up. A file behind the link still
//!   opens by its path, and like the Java this checks the path, not where a link leads.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::error::Error;
use std::ffi::OsStr;
use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use super::files::{DirEntry, FileUtility};

/// How a reference spells the assets folder, whatever the game directory is.
pub(crate) const ASSETS_PREFIX: &str = "./ldlib2/assets/";

/// `AssetMounts.Mount` — a namespace whose own files live somewhere else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    pub namespace: String,
    /// Absolute.
    pub directory: PathBuf,
    /// What to call it where people see it.
    pub display_name: String,
}

impl Mount {
    /// `isFolder` — whether `file` is this mount's folder itself, however it is spelled.
    pub fn is_folder(&self, file: &Path) -> bool {
        is_same(file, &self.directory)
    }
}

/// `AssetMounts.Folder` — a folder in a mount, with the names of the files directly in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountFolder<'a> {
    pub mount: &'a Mount,
    pub directory: PathBuf,
    /// The mount's display name, then the path in it.
    pub name: String,
    pub files: Vec<String>,
}

/// Why [`AssetMounts::mount`] refused. The Java throws an `IllegalArgumentException`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MountError {
    /// Not a namespace. The Java checks this, and the next, only for the mounts made at startup.
    InvalidNamespace,
    /// The folder is an empty path, which would be the process's own directory.
    NoDirectory,
    /// The folder is in or around `ldlib2/assets`.
    OverlapsAssets,
    /// The folder is in or around the mount of this other namespace.
    OverlapsMount(String),
}

impl fmt::Display for MountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidNamespace => write!(f, "not a namespace"),
            Self::NoDirectory => write!(f, "no folder to mount"),
            Self::OverlapsAssets => write!(f, "a mount cannot be in or around ldlib2/assets"),
            Self::OverlapsMount(other) => {
                write!(f, "a mount cannot be in or around the mount of {other}")
            }
        }
    }
}

impl Error for MountError {}

/// `AssetMounts` — which folder is a namespace's own.
#[derive(Clone, Debug)]
pub struct AssetMounts {
    game: PathBuf,
    assets: PathBuf,
    mounts: BTreeMap<String, Mount>,
}

impl AssetMounts {
    /// No mounts, for a game in `game_directory`. That is `Platform.getGamePath()`.
    pub fn new(game_directory: &Path) -> Self {
        let game = normalize(game_directory);
        Self {
            assets: game.join("ldlib2").join("assets"),
            game,
            mounts: BTreeMap::new(),
        }
    }

    /// The game directory, which references are relative to. Absolute.
    pub fn game(&self) -> &Path {
        &self.game
    }

    /// `mount` — make `directory` the home of `namespace`, replacing the one it had.
    ///
    /// A file is in one namespace, so the folder may not be in or around the assets folder or another
    /// namespace's mount. Refused, the mounts are as they were.
    pub fn mount(
        &mut self,
        namespace: &str,
        directory: &Path,
        display_name: &str,
    ) -> Result<(), MountError> {
        if !is_namespace(namespace) {
            return Err(MountError::InvalidNamespace);
        }
        if directory.as_os_str().is_empty() {
            return Err(MountError::NoDirectory);
        }
        let directory = normalize(directory);
        let overlaps = |other: &Path| is_inside(&directory, other) || is_inside(other, &directory);
        if overlaps(&self.assets) {
            return Err(MountError::OverlapsAssets);
        }
        if let Some(other) = self
            .all()
            .find(|other| other.namespace != namespace && overlaps(&other.directory))
        {
            return Err(MountError::OverlapsMount(other.namespace.clone()));
        }
        let mount = Mount {
            namespace: namespace.to_owned(),
            directory,
            display_name: display_name.to_owned(),
        };
        self.mounts.insert(namespace.to_owned(), mount);
        Ok(())
    }

    /// `unmount` — send the namespace back to the game directory. False when it was there already.
    pub fn unmount(&mut self, namespace: &str) -> bool {
        self.mounts.remove(namespace).is_some()
    }

    /// `get`.
    pub fn get(&self, namespace: &str) -> Option<&Mount> {
        self.mounts.get(namespace)
    }

    /// `all`, in namespace order.
    pub fn all(&self) -> impl Iterator<Item = &Mount> {
        self.mounts.values()
    }

    /// `directoryOf` — the folder a namespace's own files are in, there or not. `None` when it is not
    /// a namespace, which in Java is a path out of the assets folder.
    pub fn directory_of(&self, namespace: &str) -> Option<PathBuf> {
        is_namespace(namespace).then(|| match self.get(namespace) {
            Some(mount) => mount.directory.clone(),
            None => self.assets.join(namespace),
        })
    }

    /// `containing` — the mount whose folder `file` is, or is inside.
    pub fn containing(&self, file: &Path) -> Option<&Mount> {
        let file = normalize(file);
        self.all().find(|mount| is_inside(&file, &mount.directory))
    }

    /// `holdsMount` — whether `file` is a mount's folder or holds one: moved or deleted, it would take
    /// a namespace with it.
    pub fn holds_mount(&self, file: &Path) -> bool {
        let file = normalize(file);
        self.all().any(|mount| is_inside(&mount.directory, &file))
    }

    /// `foldersHolding` — every folder in a mount with a file whose name ends with `suffix` and is not
    /// just the suffix, in namespace and path order.
    pub fn folders_holding(&self, suffix: &str) -> Vec<MountFolder<'_>> {
        let mut found = Vec::new();
        for mount in self.all() {
            for (path, directory, entries) in walk(&mount.directory) {
                let mut files: Vec<String> = entries
                    .iter()
                    .filter(|entry| entry.is_file)
                    .filter_map(|entry| Some(name_of(entry)?.to_owned()))
                    .collect();
                files.sort();
                if files.iter().any(|file| has_suffix(file, suffix)) {
                    found.push(MountFolder {
                        mount,
                        directory,
                        name: join(&mount.display_name, &path),
                        files,
                    });
                }
            }
        }
        found
    }

    /// `resolve` — the file a reference `./ldlib2/assets/<namespace>/<path>` names, there or not.
    ///
    /// `None` for any other shape, and for a reference that leaves its namespace. The Java's `FilePath`
    /// then tries the path in the game directory. Doing that here would undo the check.
    pub fn resolve(&self, reference: &str) -> Option<PathBuf> {
        let inside = reference.strip_prefix(ASSETS_PREFIX)?;
        let (namespace, path) = inside.split_once('/').unwrap_or((inside, ""));
        let directory = self.directory_of(namespace)?;
        let file = normalize(&directory.join(path));
        is_inside(&file, &directory).then_some(file)
    }

    /// `toAssetPath` — the reference to a file inside a mount, whichever way its path is spelled.
    /// `None` for a file in no mount.
    ///
    /// A relative path is relative to the game directory. In Java that takes a leading `./`, and
    /// without one it is the process's own directory, which need not be the game's.
    pub fn to_asset_path(&self, file: &Path) -> Option<String> {
        let file = normalize(&self.game.join(file));
        let mount = self.containing(&file)?;
        let path = spell(relative(&file, &mount.directory)?)?;
        Some(format!("{ASSETS_PREFIX}{}", join(&mount.namespace, &path)))
    }
}

/// `PackAssets.Root` — one read-only layer: a mod's or a resource pack's `assets` folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetLayer {
    /// Holds a folder for each namespace.
    pub root: PathBuf,
    /// What a person would call it: the mod's file, or the resource pack.
    pub source: String,
}

/// `PackAssets.Place` — a folder in a namespace. `path` is empty for the namespace's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub namespace: String,
    pub path: String,
}

/// `PackAssets.Namespace` — what the layers hold for one namespace.
#[derive(Clone, Debug, Default)]
struct Held {
    /// The namespace's folder in each layer that has one, topmost first, and the layer's name.
    roots: Vec<(DirEntry, String)>,
    /// By folder, the names of the files in it.
    files: BTreeMap<String, BTreeSet<String>>,
    /// Each file name from its first dot on, so that asking about a suffix is a handful of strings.
    endings: BTreeSet<String>,
}

impl Held {
    fn add_files(&mut self, root: &Path) {
        for (path, _, entries) in walk(root) {
            if !path.is_empty() && !is_file_path(&path) {
                continue;
            }
            let names = entries
                .iter()
                .filter(|entry| entry.is_file)
                .filter_map(name_of)
                .filter(|name| is_file_path(name));
            for name in names {
                let ending = name.find('.').map(|dot| name[dot..].to_owned());
                self.endings.extend(ending);
                let files = self.files.entry(path.clone()).or_default();
                files.insert(name.to_owned());
            }
        }
    }
}

/// `PackAssets` — the layers under every namespace's own folder.
///
/// They are walked once, when this is made. It is asked through [`AssetFiles`], which knows the mounts
/// that hide it. The default is no layers at all.
#[derive(Clone, Debug, Default)]
pub struct PackAssets {
    namespaces: BTreeMap<String, Held>,
    suffixes: BTreeSet<String>,
}

impl PackAssets {
    /// Walk the layers, given topmost first.
    pub fn new(layers: impl IntoIterator<Item = AssetLayer>) -> Self {
        let mut namespaces: BTreeMap<String, Held> = BTreeMap::new();
        for layer in layers {
            for folder in FileUtility::list_directory(&layer.root) {
                let Some(namespace) = name_of(&folder).filter(|name| is_namespace(name)) else {
                    continue;
                };
                if folder.is_dir {
                    let held = namespaces.entry(namespace.to_owned()).or_default();
                    held.add_files(&folder.path);
                    held.roots.push((folder, layer.source.clone()));
                }
            }
        }
        Self {
            namespaces,
            suffixes: BTreeSet::new(),
        }
    }

    /// `registerSuffix` — a file name ending that marks a namespace as holding assets.
    ///
    /// Every mod has textures and translations, and a namespace of only those is nobody's assets: its
    /// folders are not listed until it holds a file with a registered ending. Its files are still
    /// found by name. An empty suffix would mark everything, and is ignored.
    pub fn register_suffix(&mut self, suffix: &str) {
        if !suffix.is_empty() {
            self.suffixes.insert(suffix.to_owned());
        }
    }

    fn is_listed(&self, held: &Held) -> bool {
        let is_held = |suffix: &String| held.endings.iter().any(|own| own.ends_with(suffix));
        self.suffixes.iter().any(is_held)
    }

    /// The topmost layer's file or listed folder at `path`, and the layer's name.
    fn locate(&self, namespace: &str, path: &str) -> Option<(PathBuf, &str)> {
        if !path.is_empty() && !is_file_path(path) {
            return None;
        }
        let held = self.namespaces.get(namespace)?;
        let (found, source) = held
            .roots
            .iter()
            .map(|(root, source)| (root.path.join(path), source.as_str()))
            .find(|(file, _)| FileUtility::exists(file))?;
        (FileUtility::is_file(&found) || self.is_listed(held)).then_some((found, source))
    }

    /// `folder` — what every layer holds in a listed folder, topmost first.
    fn list(&self, namespace: &str, path: &str) -> Vec<DirEntry> {
        if !path.is_empty() && !is_file_path(path) {
            return Vec::new();
        }
        self.namespaces
            .get(namespace)
            .filter(|held| self.is_listed(held))
            .into_iter()
            .flat_map(|held| &held.roots)
            .map(|(root, _)| root.path.join(path))
            // Whatever is under a file is not in a folder of that name.
            .take_while(|folder| !FileUtility::is_file(folder))
            .flat_map(|folder| FileUtility::list_directory(&folder))
            .filter(|entry| name_of(entry).is_some_and(is_file_path))
            .collect()
    }
}

/// `FileUtility.DirEntry` with its `packed` flag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetEntry {
    /// Its `path` is the one it has in the namespace's own folder, there or not. The rest is of the
    /// file it is read from.
    pub entry: DirEntry,
    /// Only the layers hold it.
    pub packed: bool,
}

/// `AssetFiles` — a namespace's files as everything reads them: its own folder, then the layers.
///
/// A file only the layers hold is still named by the path it would have in the namespace's folder, so
/// code that handles files by path treats it as any other. A file saved at that path lies over it.
///
/// A mounted namespace is its folder and nothing else.
#[derive(Clone, Debug)]
pub struct AssetFiles {
    pub mounts: AssetMounts,
    pub packs: PackAssets,
}

impl AssetFiles {
    /// Where `file` is read from: itself when it is there, or else the topmost layer's.
    ///
    /// What this gives for a file that [`AssetFiles::is_packed`] is not to be written to. A folder can
    /// be in several layers, so read one with [`AssetFiles::list`].
    pub fn locate(&self, file: &Path) -> Option<PathBuf> {
        if FileUtility::exists(file) {
            return Some(file.to_path_buf());
        }
        Some(self.packed(file)?.0)
    }

    /// `isPacked` and `isReadOnly` — whether only the layers hold `file`.
    pub fn is_packed(&self, file: &Path) -> bool {
        self.packed(file).is_some()
    }

    /// `sourceOf` — what a person would call the place `file` is read from: the mod or the resource
    /// pack, or the namespace for a folder, which can be in several.
    ///
    /// `None` when it is in its own folder or nowhere. The Java names a namespace nothing holds.
    pub fn source_of(&self, file: &Path) -> Option<String> {
        Some(self.packed(file)?.1)
    }

    /// `holdsPacked` — whether moving or deleting `file` would leave something behind, because the
    /// layers hold it or a folder of the same path.
    pub fn holds_packed(&self, file: &Path) -> bool {
        if self.is_assets_folder(file) {
            return self.namespaces().next().is_some();
        }
        self.is_packed(file)
            || self.spot(file).is_some_and(|(namespace, path)| {
                let held = self.packs.locate(&namespace, &path);
                held.is_some_and(|(found, _)| FileUtility::is_dir(&found))
            })
    }

    /// `list` — what a folder holds, its own entries first and then what only the layers hold there. In
    /// the assets folder itself those are the namespaces.
    pub fn list(&self, directory: &Path) -> Vec<AssetEntry> {
        let own = FileUtility::list_directory(directory)
            .into_iter()
            .map(|entry| AssetEntry {
                entry,
                packed: false,
            });
        let layers = self.packed_entries(directory);
        let packed = layers.into_iter().filter_map(|entry| {
            let path = directory.join(name_of(&entry)?);
            Some(AssetEntry {
                entry: DirEntry { path, ..entry },
                packed: true,
            })
        });
        let mut seen = HashSet::new();
        own.chain(packed)
            .filter(|listed| seen.insert(listed.entry.path.clone()))
            .collect()
    }

    /// `PackAssets.namespaces` — the namespaces the layers hold assets in, sorted.
    pub fn namespaces(&self) -> impl Iterator<Item = &str> {
        self.listed().map(|(namespace, _)| namespace)
    }

    /// `PackAssets.foldersHolding` — every folder in the layers with a file whose name ends with
    /// `suffix` and is not just the suffix, in namespace and path order. The mounts' own are
    /// [`AssetMounts::folders_holding`].
    pub fn packed_folders_holding(&self, suffix: &str) -> Vec<Place> {
        self.unmounted()
            .flat_map(|(namespace, held)| {
                held.files
                    .iter()
                    .filter(|(_, files)| files.iter().any(|file| has_suffix(file, suffix)))
                    .map(move |(path, _)| Place {
                        namespace: namespace.to_owned(),
                        path: path.clone(),
                    })
            })
            .collect()
    }

    /// `PackAssets.open` and `ResourceHelper.isResourceExist` — the file a resource location names.
    pub fn find(&self, namespace: &str, path: &str) -> Option<PathBuf> {
        if !is_file_path(path) {
            return None;
        }
        self.locate(&self.mounts.directory_of(namespace)?.join(path))
            .filter(|file| FileUtility::is_file(file))
    }

    /// `ResourceHelper.isTextureExist` — `path` without the `textures/` or the `.png`.
    pub fn texture_exists(&self, namespace: &str, path: &str) -> bool {
        let file = format!("textures/{path}.png");
        self.find(namespace, &file).is_some()
    }

    /// `ResourceHelper.isModelExist` — `path` without the `models/` or the `.json`.
    pub fn model_exists(&self, namespace: &str, path: &str) -> bool {
        let file = format!("models/{path}.json");
        self.find(namespace, &file).is_some()
    }

    fn unmounted(&self) -> impl Iterator<Item = (&str, &Held)> {
        self.packs
            .namespaces
            .iter()
            .filter(|(namespace, _)| self.mounts.get(namespace).is_none())
            .map(|(namespace, held)| (namespace.as_str(), held))
    }

    fn listed(&self) -> impl Iterator<Item = (&str, &Held)> {
        self.unmounted()
            .filter(|(_, held)| self.packs.is_listed(held))
    }

    /// Where a file only the layers hold is, and what to call that.
    fn packed(&self, file: &Path) -> Option<(PathBuf, String)> {
        if FileUtility::exists(file) {
            return None;
        }
        let (namespace, path) = self.spot(file)?;
        let (found, source) = self.packs.locate(&namespace, &path)?;
        let source = source.to_owned();
        let source = if FileUtility::is_dir(&found) { namespace } else { source };
        Some((found, source))
    }

    fn packed_entries(&self, directory: &Path) -> Vec<DirEntry> {
        if FileUtility::is_file(directory) {
            return Vec::new();
        }
        if self.is_assets_folder(directory) {
            return self
                .listed()
                .filter_map(|(_, held)| Some(held.roots.first()?.0.clone()))
                .collect();
        }
        self.spot(directory)
            .map(|(namespace, path)| self.packs.list(&namespace, &path))
            .unwrap_or_default()
    }

    fn is_assets_folder(&self, file: &Path) -> bool {
        is_same(file, &self.mounts.assets)
    }

    /// `spotOf` — the namespace `file` is in and its path there, or `None` when the layers have no say:
    /// outside the assets folder, or in a mounted namespace.
    fn spot(&self, file: &Path) -> Option<(String, String)> {
        let file = normalize(file);
        let inside = spell(relative(&file, &self.mounts.assets)?)?;
        let (namespace, path) = inside.split_once('/').unwrap_or((&inside, ""));
        (is_namespace(namespace) && self.mounts.get(namespace).is_none())
            .then(|| (namespace.to_owned(), path.to_owned()))
    }
}

/// `CustomResourcePack.getRootResource("pack.mcmeta")` — the description of a folder shown to the game
/// as a pack. `pack_format` is the running version's, `SharedConstants.getPackVersion(type)`.
///
/// The Java's fallback text ends in two full stops. This has one.
pub fn pack_metadata(namespace: &str, pack_format: u32) -> Value {
    json!({
        "pack": {
            "pack_format": pack_format,
            "description": {
                "translate": format!("Generated resources for {namespace}"),
                "fallback": "Mod resources.",
            },
        },
    })
}

/// `PackAssets.isFilePath` — whether a `/`-separated path could be a file's on any disk, and so inside
/// whatever folder it is joined to.
///
/// It has no empty name, no name ending in a dot or a space (which covers `.` and `..`), and none of
/// the characters Windows refuses. Those include the backslash and the colon, so it is never absolute.
pub fn is_file_path(path: &str) -> bool {
    path.split('/').all(|name| {
        !name.is_empty()
            && !name.ends_with(['.', ' '])
            && !name.contains(|c: char| c < ' ' || "\\:*?\"<>|".contains(c))
    })
}

/// `ResourceLocation.isValidNamespace`, less the ones that are no folder of their own: nothing at all,
/// and anything ending in a dot. That is `..`, and on Windows `demo.`, which opens `demo`.
pub(super) fn is_namespace(namespace: &str) -> bool {
    is_file_path(namespace) && namespace.bytes().all(is_namespace_byte)
}

/// `ResourceLocation.validNamespaceChar`.
pub(super) fn is_namespace_byte(byte: u8) -> bool {
    matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.')
}

fn has_suffix(file: &str, suffix: &str) -> bool {
    file.len() > suffix.len() && file.ends_with(suffix)
}

/// The entry's own name. `None` when it is not text, since no reference could spell it.
fn name_of(entry: &DirEntry) -> Option<&str> {
    entry.path.file_name()?.to_str()
}

/// Two `/`-separated paths as one, where either may be empty.
fn join(parent: &str, child: &str) -> String {
    match (parent, child) {
        ("", only) | (only, "") => only.to_owned(),
        _ => format!("{parent}/{child}"),
    }
}

/// `Path.toAbsolutePath().normalize()`. It looks at the path alone, so a link is not followed.
pub(crate) fn normalize(path: &Path) -> PathBuf {
    // `absolute` refuses an empty path, which in Java is the current directory.
    let path = Path::new(".").join(path);
    let absolute = std::path::absolute(&path).unwrap_or(path);
    let mut normal = PathBuf::new();
    for component in absolute.components() {
        if component == Component::ParentDir {
            normal.pop();
        // A wasm has no current directory, so `absolute` fails and the `.` this joined on stays. Java's
        // `normalize` drops it either way, and a path that keeps it is refused by whoever roots at the game.
        } else if component != Component::CurDir {
            normal.push(component);
        }
    }
    normal
}

/// `base.relativize(path)`, or `None` when `path` is not `base` or inside it. Both are normalized.
///
/// Names compare as the platform's paths do in Java: on Windows, without regard to case.
pub(crate) fn relative<'a>(path: &'a Path, base: &Path) -> Option<&'a Path> {
    let is_same = |a: &OsStr, b: &OsStr| {
        a == b
            || cfg!(windows)
                && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    };
    let mut rest = path.components();
    base.components()
        .all(|name| {
            rest.next()
                .is_some_and(|own| is_same(own.as_os_str(), name.as_os_str()))
        })
        .then_some(rest.as_path())
}

fn is_inside(path: &Path, base: &Path) -> bool {
    relative(path, base).is_some()
}

/// Whether `file`, however it is spelled, is `folder`, which is normalized.
pub(crate) fn is_same(file: &Path, folder: &Path) -> bool {
    relative(&normalize(file), folder).is_some_and(|rest| rest.as_os_str().is_empty())
}

/// A relative path as a reference spells it, with `/` whatever the platform.
pub(crate) fn spell(relative: &Path) -> Option<String> {
    let names: Option<Vec<&str>> = relative.iter().map(OsStr::to_str).collect();
    Some(names?.join("/"))
}

/// Every folder under `root`, itself first and in path order: its path from there, where it is, and
/// what it holds. A linked folder counts as empty.
fn walk(root: &Path) -> Vec<(String, PathBuf, Vec<DirEntry>)> {
    let mut found = Vec::new();
    let mut pending = vec![(String::new(), root.to_path_buf())];
    while let Some((path, directory)) = pending.pop() {
        let entries = if !path.is_empty() && directory.is_symlink() {
            Vec::new()
        } else {
            FileUtility::list_directory(&directory)
        };
        pending.extend(
            entries
                .iter()
                .filter(|entry| entry.is_dir)
                .filter_map(|entry| Some((join(&path, name_of(entry)?), entry.path.clone()))),
        );
        found.push((path, directory, entries));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::scope::Scope;
    use std::fs;

    const SUFFIX: &str = ".ui.nbt";

    /// A directory of this test's own, removed at the end of it.
    fn scratch(test: &str) -> (PathBuf, Scope<'static>) {
        let dir = std::env::temp_dir().join(format!("ldlib2-assets-{}-{test}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let remove = dir.clone();
        let scope = Scope::new(move || {
            let _ = fs::remove_dir_all(remove);
        });
        (dir, scope)
    }

    /// A file whose content says which one it is.
    fn write(file: &Path, content: &str) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }

    fn layer(root: &Path, source: &str) -> AssetLayer {
        AssetLayer {
            root: root.join(source),
            source: source.to_owned(),
        }
    }

    /// A game over two mods, `high` above `low`, with [`SUFFIX`] registered.
    fn layered(root: &Path) -> AssetFiles {
        write(&root.join("low/demo/ui/a.ui.nbt"), "low a");
        write(&root.join("low/demo/ui/b.ui.nbt"), "low b");
        write(&root.join("low/demo/textures/x.png"), "low x");
        write(&root.join("low/plain/textures/y.png"), "low y");
        write(&root.join("high/demo/ui/a.ui.nbt"), "high a");
        write(&root.join("high/demo/ui/Boss 技能/hit.ui.nbt"), "high hit");
        let mut packs = PackAssets::new([layer(root, "high"), layer(root, "low")]);
        packs.register_suffix(SUFFIX);
        AssetFiles {
            mounts: AssetMounts::new(&root.join("game")),
            packs,
        }
    }

    fn read(files: &AssetFiles, file: &Path) -> Option<String> {
        fs::read_to_string(files.locate(file)?).ok()
    }

    /// The names in a folder, each with whether it is packed.
    fn names(files: &AssetFiles, directory: &Path) -> Vec<(String, bool)> {
        let mut names: Vec<_> = files
            .list(directory)
            .iter()
            .map(|listed| {
                assert_eq!(listed.entry.path.parent(), Some(directory));
                (name_of(&listed.entry).unwrap().to_owned(), listed.packed)
            })
            .collect();
        names.sort();
        names
    }

    fn packed(name: &str) -> (String, bool) {
        (name.to_owned(), true)
    }

    /// The Java's own cases, and the ones its other two rules had.
    #[test]
    fn a_file_path_is_one_any_disk_could_hold() {
        for good in [
            "Boss 技能/A_TPose.es_animation.nbt",
            "材质.es_material.nbt",
            ".hidden",
            "a..b",
        ] {
            assert!(is_file_path(good), "{good}");
        }
        for bad in [
            "bad?name.nbt",
            "a:b/c.nbt",
            "trailing./c.nbt",
            "trailing /c",
            "a//c.nbt",
            "/a",
            "a/",
            "",
            ".",
            "..",
            "a/../b",
            "../a",
            "..\\a",
            "C:\\a",
            "tab\t",
        ] {
            assert!(!is_file_path(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_namespace_is_never_a_way_out() {
        assert!(is_namespace("my_mod-2.x"));
        for bad in [
            "",
            ".",
            "..",
            "...",
            "demo.",
            "Demo",
            "a/b",
            "a b",
            "a:b",
            "ชื่อ",
        ] {
            assert!(!is_namespace(bad), "{bad:?}");
        }
    }

    #[test]
    fn normalizing_is_lexical_and_an_empty_path_is_here() {
        let here = std::env::current_dir().unwrap();
        assert_eq!(normalize(Path::new("")), here);
        assert_eq!(normalize(Path::new("a/./b/../c")), here.join("a").join("c"));
    }

    #[test]
    fn a_path_is_inside_by_whole_names() {
        let base = normalize(Path::new("assets/demo"));
        let inside = |path: &str| {
            relative(&normalize(Path::new(path)), &base).map(|rest| spell(rest).unwrap())
        };
        assert_eq!(inside("assets/demo"), Some(String::new()));
        assert_eq!(inside("assets/demo/a/b"), Some("a/b".to_owned()));
        assert_eq!(inside("assets/demo2/a"), None);
        assert_eq!(inside("assets"), None);
        assert_eq!(inside("assets/demo/../other"), None);
        assert_eq!(inside("ASSETS/Demo/A").is_some(), cfg!(windows));
    }

    #[test]
    fn a_reference_resolves_through_the_mount_and_back() {
        let mut mounts = AssetMounts::new(Path::new("game"));
        let source = normalize(Path::new("source"));
        let reference = "./ldlib2/assets/demo/sub/a.nbt";
        let shipped = normalize(Path::new("game/ldlib2/assets/demo/sub/a.nbt"));
        assert_eq!(mounts.resolve(reference), Some(shipped.clone()));
        assert_eq!(mounts.to_asset_path(&shipped), None, "in no mount");

        mounts.mount("demo", Path::new("source"), "Demo").unwrap();
        let file = source.join("sub").join("a.nbt");
        assert_eq!(mounts.resolve(reference), Some(file.clone()));
        // Absolute, relative to the game, and the long way round: all one reference.
        for spelling in [
            file.as_path(),
            Path::new("./../source/sub/a.nbt"),
            Path::new("../source/x/../sub/a.nbt"),
        ] {
            assert_eq!(mounts.to_asset_path(spelling).as_deref(), Some(reference));
        }

        // The mount's own folder, with a trailing slash and without.
        for folder in ["./ldlib2/assets/demo", "./ldlib2/assets/demo/"] {
            assert_eq!(mounts.resolve(folder), Some(source.clone()));
        }
        assert_eq!(
            mounts.to_asset_path(&source).as_deref(),
            Some("./ldlib2/assets/demo")
        );
    }

    #[test]
    fn a_reference_cannot_leave_its_namespace() {
        let mut mounts = AssetMounts::new(Path::new("game"));
        mounts.mount("demo", Path::new("source"), "Demo").unwrap();
        for bad in [
            "./ldlib2/assets/demo/../secret",
            "./ldlib2/assets/demo/a/../../secret",
            "./ldlib2/assets/plain/../demo/a",
            "./ldlib2/assets/demo//etc/passwd",
            "./ldlib2/assets/../a",
            "./ldlib2/assets/",
            "./elsewhere/demo/a",
            "",
        ] {
            assert_eq!(mounts.resolve(bad), None, "{bad:?}");
        }
        assert!(mounts.resolve("./ldlib2/assets/demo/a/../b").is_some());
    }

    #[test]
    fn a_folder_is_in_one_namespace() {
        let mut mounts = AssetMounts::new(Path::new("game"));
        let mut mount = |namespace: &str, path: &str| mounts.mount(namespace, Path::new(path), "x");
        assert_eq!(mount("..", "a"), Err(MountError::InvalidNamespace));
        assert_eq!(mount("demo", ""), Err(MountError::NoDirectory));
        for around in ["game/ldlib2/assets/elsewhere", "game/ldlib2/assets", "game"] {
            assert_eq!(mount("demo", around), Err(MountError::OverlapsAssets));
        }
        assert_eq!(mount("demo", "source/demo"), Ok(()));
        for around in ["source/demo/inner", "source/demo", "source"] {
            let error = MountError::OverlapsMount("demo".to_owned());
            assert_eq!(mount("other", around), Err(error));
        }
        // A longer name is not inside the shorter one, and a namespace can move into its own folder.
        assert_eq!(mount("other", "source/demo2"), Ok(()));
        assert_eq!(mount("demo", "source/demo/inner"), Ok(()));

        let inner = normalize(Path::new("source/demo/inner"));
        assert_eq!(mounts.get("demo").unwrap().directory, inner);
        assert_eq!(mounts.directory_of("demo"), Some(inner.clone()));
        assert_eq!(
            mounts.containing(&inner.join("a")).unwrap().namespace,
            "demo"
        );
        assert_eq!(mounts.containing(Path::new("source/demo")), None);
        let demo = mounts.get("demo").unwrap();
        assert!(demo.is_folder(Path::new("source/x/../demo/inner/")));
        assert!(!demo.is_folder(&inner.join("a")) && !demo.is_folder(Path::new("source")));
        assert!(mounts.holds_mount(Path::new("source")) && mounts.holds_mount(&inner));
        assert!(!mounts.holds_mount(&inner.join("a")));

        assert!(mounts.unmount("demo"));
        assert!(!mounts.unmount("demo"), "it is gone already");
        assert_eq!(
            mounts.directory_of("demo"),
            Some(normalize(Path::new("game/ldlib2/assets/demo")))
        );
        assert_eq!(mounts.directory_of(".."), None);
    }

    #[test]
    fn a_mounts_folders_are_named_after_it() {
        let (dir, _scope) = scratch("mount-folders");
        let source = dir.join("source");
        write(&source.join("top.ui.nbt"), "");
        write(&source.join("sub/a.ui.nbt"), "");
        write(&source.join("sub/notes.txt"), "");
        write(&source.join("deeper/inner/b.ui.nbt"), "");
        write(&source.join("other/notes.txt"), "");
        // Nothing but the suffix is a file without a name.
        write(&source.join("bare/.ui.nbt"), "");

        let mut mounts = AssetMounts::new(&dir.join("game"));
        mounts.mount("demo", &source, "Folders").unwrap();
        mounts.mount("gone", &dir.join("missing"), "Gone").unwrap();
        let found = mounts.folders_holding(SUFFIX);
        let named: Vec<_> = found.iter().map(|folder| folder.name.as_str()).collect();
        assert_eq!(named, ["Folders", "Folders/deeper/inner", "Folders/sub"]);
        assert_eq!(found[2].files, ["a.ui.nbt", "notes.txt"]);
        assert_eq!(found[2].directory, normalize(&source).join("sub"));
        assert_eq!(found[2].mount.namespace, "demo");
        assert!(mounts.folders_holding(".none").is_empty());
    }

    #[test]
    fn the_topmost_layer_wins_and_the_own_folder_lies_over_it() {
        let (dir, _scope) = scratch("layers");
        let files = layered(&dir);
        let folder = dir.join("game/ldlib2/assets/demo/ui");
        let (a, b) = (folder.join("a.ui.nbt"), folder.join("b.ui.nbt"));
        assert_eq!(read(&files, &a).as_deref(), Some("high a"));
        assert_eq!(read(&files, &b).as_deref(), Some("low b"));
        assert!(files.is_packed(&a) && files.holds_packed(&a));
        assert_eq!(files.source_of(&a).as_deref(), Some("high"));
        assert_eq!(files.source_of(&b).as_deref(), Some("low"));
        assert_eq!(files.source_of(&folder).as_deref(), Some("demo"));
        let everything = [packed("Boss 技能"), packed("a.ui.nbt"), packed("b.ui.nbt")];
        assert_eq!(names(&files, &folder), everything);

        write(&a, "mine");
        assert_eq!(read(&files, &a).as_deref(), Some("mine"));
        assert!(!files.is_packed(&a) && !files.holds_packed(&a));
        assert_eq!(files.source_of(&a), None);
        assert!(files.holds_packed(&folder), "it still holds the others");
        let own = ("a.ui.nbt".to_owned(), false);
        assert_eq!(names(&files, &folder)[1..], [own, packed("b.ui.nbt")]);

        fs::remove_file(&a).unwrap();
        assert_eq!(read(&files, &a).as_deref(), Some("high a"));
    }

    #[test]
    fn a_file_over_a_folder_of_its_name_hides_what_is_in_it() {
        let (dir, _scope) = scratch("file-over-folder");
        write(&dir.join("high/demo/ui/both"), "file");
        write(&dir.join("low/demo/ui/both/inner.txt"), "inner");
        write(&dir.join("high/demo/ui/way/inner.txt"), "inner");
        write(&dir.join("low/demo/ui/way"), "file");
        let files = layered(&dir);
        let folder = dir.join("game/ldlib2/assets/demo/ui");
        assert_eq!(read(&files, &folder.join("both")).as_deref(), Some("file"));
        assert_eq!(files.list(&folder.join("both")), []);
        assert_eq!(names(&files, &folder.join("way")), [packed("inner.txt")]);

        write(&folder.join("way"), "mine");
        assert_eq!(files.list(&folder.join("way")), []);
    }

    #[test]
    fn a_packed_entry_has_the_size_of_the_file_it_is_read_from() {
        let (dir, _scope) = scratch("attributes");
        let files = layered(&dir);
        let listed = files.list(&dir.join("game/ldlib2/assets/demo/ui"));
        let find = |name: &str| {
            listed
                .iter()
                .find(|e| e.entry.path.ends_with(name))
                .unwrap()
        };
        let a = &find("a.ui.nbt").entry;
        assert_eq!((a.is_file, a.size), (true, "high a".len() as u64));
        assert!(find("Boss 技能").entry.is_dir);
    }

    #[test]
    fn a_namespace_without_assets_is_found_but_not_listed() {
        let (dir, _scope) = scratch("unlisted");
        let mut files = layered(&dir);
        let assets = dir.join("game/ldlib2/assets");
        assert_eq!(files.namespaces().collect::<Vec<_>>(), ["demo"]);
        assert_eq!(names(&files, &assets), [packed("demo")]);
        assert!(files.holds_packed(&assets));

        let plain = assets.join("plain");
        assert_eq!(files.locate(&plain), None);
        assert!(!files.holds_packed(&plain));
        assert_eq!(files.source_of(&plain), None);
        assert_eq!(names(&files, &plain.join("textures")), []);
        assert_eq!(
            read(&files, &plain.join("textures/y.png")).as_deref(),
            Some("low y")
        );

        // An empty suffix would match everything. A late one is answered without another walk.
        files.packs.register_suffix("");
        assert_eq!(files.namespaces().count(), 1);
        files.packs.register_suffix(".png");
        assert_eq!(files.namespaces().collect::<Vec<_>>(), ["demo", "plain"]);
        assert_eq!(names(&files, &plain), [packed("textures")]);
    }

    #[test]
    fn the_layers_folders_are_offered_by_suffix() {
        let (dir, _scope) = scratch("places");
        write(&dir.join("low/demo/bare/.ui.nbt"), "");
        let files = layered(&dir);
        let places = files.packed_folders_holding(SUFFIX);
        let paths: Vec<_> = places.iter().map(|place| place.path.as_str()).collect();
        assert_eq!(paths, ["ui", "ui/Boss 技能"]);
        assert_eq!(places[0].namespace, "demo");
        // Asked for by suffix, a namespace need not be a listed one.
        assert_eq!(files.packed_folders_holding(".png").len(), 2);
    }

    #[test]
    fn a_mount_hides_the_layers() {
        let (dir, _scope) = scratch("hidden");
        let mut files = layered(&dir);
        let file = dir.join("game/ldlib2/assets/demo/ui/a.ui.nbt");
        let source = dir.join("source");
        write(&source.join("ui/own.ui.nbt"), "own");

        files.mounts.mount("demo", &source, "demo").unwrap();
        assert_eq!(files.find("demo", "ui/a.ui.nbt"), None);
        assert_eq!(files.locate(&file), None);
        assert_eq!(files.namespaces().count(), 0);
        assert!(files.packed_folders_holding(SUFFIX).is_empty());
        assert_eq!(names(&files, &source.join("ui")).len(), 1);
        assert!(files.find("demo", "ui/own.ui.nbt").is_some());

        files.mounts.unmount("demo");
        assert!(files.is_packed(&file));
        assert_eq!(files.find("demo", "ui/own.ui.nbt"), None);
    }

    #[test]
    fn bad_names_and_ways_out_are_nowhere() {
        let (dir, _scope) = scratch("nowhere");
        let files = layered(&dir);
        write(&dir.join("low/secret.nbt"), "secret");
        let absolute = dir.join("low/secret.nbt");
        for path in [
            "",
            ".",
            "..",
            "ui//a.ui.nbt",
            "../demo/ui/a.ui.nbt",
            "ui/../ui/a.ui.nbt",
            "../secret.nbt",
            "..\\secret.nbt",
            absolute.to_str().unwrap(),
            "a?b",
            "ui",
            "ui/missing.ui.nbt",
        ] {
            assert_eq!(files.find("demo", path), None, "{path:?}");
        }
        assert_eq!(files.find("..", "low/secret.nbt"), None);
        // Windows drops the dot, and would open the folder of `demo`.
        write(&dir.join("game/ldlib2/assets/demo/own.txt"), "own");
        assert_eq!(files.find("demo.", "own.txt"), None);
        assert_eq!(files.find("nobody", "a"), None);
        assert!(files.find("demo", "ui/a.ui.nbt").is_some());

        let typed = dir.join("game/ldlib2/assets/demo/a?b");
        assert_eq!(files.locate(&typed), None);
        assert!(!files.is_packed(&typed) && !files.holds_packed(&typed));
        // Outside the assets folder there is only the disk.
        assert!(!files.holds_packed(&dir) && files.locate(&dir).is_some());
        assert_eq!(files.locate(&dir.join("missing")), None);
        assert_eq!(files.list(&dir.join("missing")), []);
    }

    #[test]
    fn textures_and_models_are_named_without_folder_or_extension() {
        let (dir, _scope) = scratch("resources");
        let files = layered(&dir);
        write(&dir.join("game/ldlib2/assets/demo/models/m.json"), "{}");
        assert!(files.texture_exists("demo", "x") && files.model_exists("demo", "m"));
        assert!(!files.texture_exists("demo", "m") && !files.model_exists("demo", "x"));
        assert!(!files.texture_exists("demo", "textures/x.png"));
    }

    #[test]
    fn no_layers_is_just_the_disk() {
        let (dir, _scope) = scratch("bare");
        let assets = dir.join("ldlib2/assets");
        write(&assets.join("demo/a.txt"), "a");
        fs::create_dir_all(assets.join("demo/empty")).unwrap();
        // A layer that is not there is a layer with nothing in it.
        let files = AssetFiles {
            mounts: AssetMounts::new(&dir),
            packs: PackAssets::new([layer(&dir, "missing")]),
        };
        assert_eq!(names(&files, &assets), [("demo".to_owned(), false)]);
        assert_eq!(files.list(&assets.join("demo/empty")), []);
        assert!(!files.holds_packed(&assets));
        assert!(files.find("demo", "a.txt").is_some());
    }

    /// Unix only, because making a link on Windows takes a privilege a test cannot assume.
    #[cfg(unix)]
    #[test]
    fn a_link_to_its_own_parent_does_not_loop() {
        let (dir, _scope) = scratch("loop");
        write(&dir.join("sub/a.ui.nbt"), "");
        std::os::unix::fs::symlink(&dir, dir.join("sub/up")).unwrap();
        let paths: Vec<_> = walk(&dir).into_iter().map(|(path, ..)| path).collect();
        assert_eq!(paths, ["", "sub", "sub/up"]);
    }

    #[test]
    fn the_made_up_pack_describes_itself() {
        assert_eq!(
            pack_metadata("ldlib2", 34),
            json!({ "pack": {
                "pack_format": 34,
                "description": {
                    "translate": "Generated resources for ldlib2",
                    "fallback": "Mod resources.",
                },
            }})
        );
    }
}
