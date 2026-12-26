//! `utils.FileUtility` — listing a directory once, and JSON files.
//!
//! # What was dropped
//!
//! - `readNbt` reads Minecraft's binary format, and this crate has no NBT.
//! - `readInputStream` is [`std::io::read_to_string`], and `writeInputStream` is
//!   `contents.as_bytes()`, which already implements `Read`.
//! - `tryExtractFromFile` is [`FileUtility::load_json`] asked for a `Map<String, Value>`: a file that
//!   holds something other than an object is an error by the type.
//! - `DirEntry.packed` is only ever true for the entries `AssetFiles` adds from resource packs. It
//!   belongs with that class.
//!
//! # Deviations
//!
//! - The Java swallows every exception and returns null or false. These return the
//!   [`io::Error`], so a missing file can be told from a broken one. `.ok()` is the Java's answer.
//! - Gson's reader is lenient: it takes comments and unquoted names, and reads an empty file as
//!   null. This is JSON only, and an empty file is an error.
//! - Gson leaves null members out of the objects it writes. Here null is a value and is written.
//!
//! # Where the files are
//!
//! [`FileUtility`] asks [`file_store`] rather than `std::fs` itself, and [`set_file_store`] replaces it.
//! The default is [`System`], the game's folder. A wasm has no folder of its own, so a mod installs the
//! game's [`ConfigFiles`](mod_api::ConfigHost) there and every read and write goes to `config/<mod id>/`.
//!
//! It is a thread-local rather than an argument because [`FileUtility`] is a unit struct of statics with
//! nobody to hand a store to — the same reason [`clock`](crate::utils::clock) is one.

use std::cell::RefCell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use serde::Serialize;
use serde::de::DeserializeOwned;

/// `FileUtility.DirEntry` — a directory entry, with what the listing already found out about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    /// `file`.
    pub path: PathBuf,
    /// `directory`, as `File.isDirectory()` would answer.
    pub is_dir: bool,
    /// `regularFile`, as `File.isFile()` would answer.
    pub is_file: bool,
    /// `size`, in bytes.
    pub size: u64,
    /// `lastModified`. The epoch where the platform does not say, as `File.lastModified()` gives 0.
    pub last_modified: SystemTime,
}

/// Where [`FileUtility`] reads, writes and lists.
///
/// Five questions, because that is what [`ConfigFiles`](mod_api::ConfigHost) answers and what a wasm has.
/// [`System`] is `std::fs`, and is what a process gets unless [`set_file_store`] says otherwise.
pub trait FileStore {
    /// The bytes at `path`.
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;

    /// Writes `bytes` at `path`, making the folders it needs.
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;

    /// One level of `directory`, each entry with its attributes, in no particular order. A path that is
    /// missing, unreadable or not a directory lists as empty.
    fn list(&self, directory: &Path) -> Vec<DirEntry>;

    /// What is at `path`, or `None` where nothing is.
    fn stat(&self, path: &Path) -> Option<DirEntry>;

    /// Deletes the file at `path`.
    fn remove(&self, path: &Path) -> io::Result<()>;

    /// Moves `from` to `to`, replacing what is there. A store with no move of its own reads, writes and
    /// deletes, which is what [`ConfigFiles`] needs.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let bytes = self.read(from)?;
        self.write(to, &bytes)?;
        self.remove(from)
    }
}

/// [`FileStore`] over `std::fs` — the game's folder.
struct System;

impl FileStore for System {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        fs::read(path)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, bytes)
    }

    fn list(&self, directory: &Path) -> Vec<DirEntry> {
        let Ok(entries) = fs::read_dir(directory) else {
            return Vec::new();
        };
        entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let path = entry.path();
                // This one does not follow links, which is what makes it free on Windows.
                let own = entry.metadata().ok()?;
                let metadata = if own.is_symlink() {
                    fs::metadata(&path).unwrap_or(own)
                } else {
                    own
                };
                Some(DirEntry {
                    path,
                    is_dir: metadata.is_dir(),
                    is_file: metadata.is_file(),
                    size: metadata.len(),
                    last_modified: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                })
            })
            .collect()
    }

    fn stat(&self, path: &Path) -> Option<DirEntry> {
        // Links are followed, as they are in a listing.
        let metadata = fs::metadata(path).ok()?;
        Some(DirEntry {
            path: path.to_path_buf(),
            is_dir: metadata.is_dir(),
            is_file: metadata.is_file(),
            size: metadata.len(),
            last_modified: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        })
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }
}

thread_local! {
    static STORE: RefCell<Rc<dyn FileStore>> = RefCell::new(Rc::new(System));
}

/// Does something with the store [`FileUtility`] uses.
fn with<T>(act: impl FnOnce(&dyn FileStore) -> T) -> T {
    STORE.with(|store| act(&**store.borrow()))
}

/// Gives [`FileUtility`] another store, for as long as this thread lives. A wasm has no folder, so a mod
/// hands it the game's [`ConfigFiles`](mod_api::ConfigHost) here.
pub fn set_file_store(store: Rc<dyn FileStore>) {
    STORE.with(|own| *own.borrow_mut() = store);
}

/// `FileUtility`.
pub struct FileUtility;

impl FileUtility {
    /// `listDirectory` — one level of a directory, each entry with its attributes, in no particular
    /// order.
    ///
    /// The attributes come from the enumeration where the platform supplies them, so a large
    /// directory is not a system call per entry per question. That is why the Java has this at all.
    ///
    /// Symbolic links are followed, and a broken one is listed as neither a file nor a directory. An
    /// entry that cannot be read is skipped. A path that is missing, unreadable or not a directory
    /// lists as empty.
    pub fn list_directory(directory: &Path) -> Vec<DirEntry> {
        with(|store| store.list(directory))
    }

    /// `loadJson` and `tryExtractFromFile` — read a JSON file as whatever type is asked for.
    pub fn load_json<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
        let bytes = with(|store| store.read(path))?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// `saveJson` — write a value as indented JSON, making the parent directories.
    ///
    /// The text is complete before the file is opened, so a value that cannot be written leaves the
    /// old file as it was. A bare file name works; the Java finds no parent for one, and fails.
    pub fn save_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
        let text = serde_json::to_string_pretty(value)?;
        with(|store| store.write(path, text.as_bytes()))
    }

    /// Whether anything is at `path`.
    pub fn exists(path: &Path) -> bool {
        with(|store| store.stat(path).is_some())
    }

    /// `File.isFile`.
    pub fn is_file(path: &Path) -> bool {
        with(|store| store.stat(path).is_some_and(|entry| entry.is_file))
    }

    /// `File.isDirectory`.
    pub fn is_dir(path: &Path) -> bool {
        with(|store| store.stat(path).is_some_and(|entry| entry.is_dir))
    }

    /// Moves `from` to `to`, replacing what is there.
    pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
        with(|store| store.rename(from, to))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::scope::Scope;
    use serde_json::{Map, Value, json};
    use std::collections::BTreeMap;

    /// A directory of this test's own, removed at the end of it.
    fn scratch(test: &str) -> (PathBuf, Scope<'static>) {
        let dir = std::env::temp_dir().join(format!("ldlib2-files-{}-{test}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let remove = dir.clone();
        let scope = Scope::new(move || {
            let _ = fs::remove_dir_all(remove);
        });
        (dir, scope)
    }

    #[test]
    fn a_listing_is_one_level_with_its_attributes() {
        let (dir, _scope) = scratch("listing");
        fs::write(dir.join("a.txt"), "12345").unwrap();
        fs::write(dir.join("empty"), "").unwrap();
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub").join("inner"), "").unwrap();

        let mut entries = FileUtility::list_directory(&dir);
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        let paths: Vec<_> = entries.iter().map(|entry| entry.path.clone()).collect();
        assert_eq!(
            paths,
            [dir.join("a.txt"), dir.join("empty"), dir.join("sub")]
        );

        let kinds: Vec<_> = entries
            .iter()
            .map(|entry| (entry.is_file, entry.is_dir))
            .collect();
        assert_eq!(kinds, [(true, false), (true, false), (false, true)]);
        assert_eq!((entries[0].size, entries[1].size), (5, 0));
        assert_eq!(
            entries[0].last_modified,
            fs::metadata(dir.join("a.txt")).unwrap().modified().unwrap()
        );
    }

    #[test]
    fn what_cannot_be_listed_is_empty() {
        let (dir, _scope) = scratch("unlistable");
        assert_eq!(FileUtility::list_directory(&dir), []);
        assert_eq!(FileUtility::list_directory(&dir.join("missing")), []);

        let file = dir.join("file");
        fs::write(&file, "x").unwrap();
        assert_eq!(
            FileUtility::list_directory(&file),
            [],
            "a file does not list itself"
        );
    }

    /// Unix only, because making a link on Windows takes a privilege a test cannot assume.
    #[cfg(unix)]
    #[test]
    fn links_are_followed_and_a_broken_one_is_neither_kind() {
        let (dir, _scope) = scratch("links");
        fs::write(dir.join("file"), "12345").unwrap();
        std::os::unix::fs::symlink(dir.join("file"), dir.join("good")).unwrap();
        std::os::unix::fs::symlink(dir.join("missing"), dir.join("broken")).unwrap();

        let entries = FileUtility::list_directory(&dir);
        let find = |name: &str| {
            entries
                .iter()
                .find(|entry| entry.path.ends_with(name))
                .unwrap()
        };
        assert_eq!((find("good").is_file, find("good").size), (true, 5));
        assert!(!find("broken").is_file && !find("broken").is_dir);
    }

    #[test]
    fn json_round_trips_through_directories_it_makes() {
        let (dir, _scope) = scratch("round-trip");
        let path = dir.join("made").join("for").join("it.json");
        let value = json!({ "name": "ชื่อ", "list": [1, 2.5], "none": null });
        FileUtility::save_json(&path, &value).unwrap();
        assert_eq!(FileUtility::load_json::<Value>(&path).unwrap(), value);

        // Saving again replaces the whole file, even with something shorter.
        FileUtility::save_json(&path, &json!({ "a": 1 })).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\n  \"a\": 1\n}");
    }

    #[test]
    fn a_file_that_will_not_load_says_why() {
        let (dir, _scope) = scratch("bad-load");
        let load = |text: &str| {
            let path = dir.join("file.json");
            fs::write(&path, text).unwrap();
            FileUtility::load_json::<Map<String, Value>>(&path).map_err(|error| error.kind())
        };
        assert_eq!(load("{}"), Ok(Map::new()));
        assert_eq!(
            load("[1]"),
            Err(io::ErrorKind::InvalidData),
            "not an object"
        );
        assert_eq!(load("{ a: 1 }"), Err(io::ErrorKind::InvalidData));
        assert_eq!(load(""), Err(io::ErrorKind::UnexpectedEof));

        let missing = FileUtility::load_json::<Value>(&dir.join("missing.json"));
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(
            FileUtility::load_json::<Value>(&dir).is_err(),
            "a directory is not a file"
        );
    }

    #[test]
    fn a_failed_save_leaves_the_old_file_alone() {
        let (dir, _scope) = scratch("bad-save");
        let path = dir.join("file.json");
        FileUtility::save_json(&path, &json!("old")).unwrap();

        // JSON has no way to write a list as a key.
        let unwritable = BTreeMap::from([(vec![1], 1)]);
        assert!(FileUtility::save_json(&path, &unwritable).is_err());
        assert_eq!(
            FileUtility::load_json::<Value>(&path).unwrap(),
            json!("old")
        );

        // A file where a parent directory should be.
        assert!(FileUtility::save_json(&path.join("child.json"), &json!(1)).is_err());
    }

    /// A store that keeps everything in memory, so a test can tell what [`FileUtility`] asked it from
    /// what it asked `std::fs`.
    #[derive(Default)]
    struct Memory(Rc<RefCell<BTreeMap<String, Vec<u8>>>>);

    /// A path as a key: `/`-separated, without a leading one.
    fn key(path: &Path) -> String {
        path.to_string_lossy()
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_owned()
    }

    impl FileStore for Memory {
        fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
            self.0
                .borrow()
                .get(&key(path))
                .cloned()
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not found"))
        }

        fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.0.borrow_mut().insert(key(path), bytes.to_vec());
            Ok(())
        }

        fn list(&self, directory: &Path) -> Vec<DirEntry> {
            let prefix = format!("{}/", key(directory));
            self.0
                .borrow()
                .iter()
                .filter(|(name, _)| name.starts_with(&prefix))
                .map(|(name, bytes)| DirEntry {
                    path: PathBuf::from(name),
                    is_dir: false,
                    is_file: true,
                    size: bytes.len() as u64,
                    last_modified: SystemTime::UNIX_EPOCH,
                })
                .collect()
        }

        fn stat(&self, path: &Path) -> Option<DirEntry> {
            let name = key(path);
            let all = self.0.borrow();
            let bytes = all.get(&name)?;
            Some(DirEntry {
                path: PathBuf::from(&name),
                is_dir: false,
                is_file: true,
                size: bytes.len() as u64,
                last_modified: SystemTime::UNIX_EPOCH,
            })
        }

        fn remove(&self, path: &Path) -> io::Result<()> {
            self.0
                .borrow_mut()
                .remove(&key(path))
                .map(|_| ())
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not found"))
        }
    }

    #[test]
    fn another_store_answers_instead_of_the_folder() {
        let (dir, _scope) = scratch("store");
        let kept = Rc::new(RefCell::new(BTreeMap::new()));
        let memory: Rc<dyn FileStore> = Rc::new(Memory(Rc::clone(&kept)));
        set_file_store(Rc::clone(&memory));
        let path = dir.join("kept.json");

        FileUtility::save_json(&path, &json!({ "a": 1 })).unwrap();
        assert_eq!(kept.borrow().len(), 1, "it went to the folder instead");
        assert!(!dir.join("kept.json").exists());
        assert_eq!(
            FileUtility::load_json::<Value>(&path).unwrap(),
            json!({ "a": 1 })
        );
        assert!(FileUtility::is_file(&path) && !FileUtility::is_dir(&path));
        assert_eq!(FileUtility::list_directory(&dir).len(), 1);

        // A move is a read, a write and a delete, which is all [`ConfigFiles`] offers.
        let aside = dir.join("kept.json.broken");
        FileUtility::rename(&path, &aside).unwrap();
        assert!(!FileUtility::exists(&path));
        assert_eq!(
            FileUtility::load_json::<Value>(&aside).unwrap(),
            json!({ "a": 1 })
        );

        // And the folder is back, for whatever test runs after this one.
        set_file_store(Rc::new(System));
    }
}
