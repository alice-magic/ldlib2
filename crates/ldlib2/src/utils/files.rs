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

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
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

    /// `loadJson` and `tryExtractFromFile` — read a JSON file as whatever type is asked for.
    pub fn load_json<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }

    /// `saveJson` — write a value as indented JSON, making the parent directories.
    ///
    /// The text is complete before the file is opened, so a value that cannot be written leaves the
    /// old file as it was. A bare file name works; the Java finds no parent for one, and fails.
    pub fn save_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
        let text = serde_json::to_string_pretty(value)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, text)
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
}
