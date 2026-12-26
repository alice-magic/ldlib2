//! [`FileUtility`](ldlib2::utils::files::FileUtility)'s files, from the game's [`ConfigFiles`].
//!
//! A wasm has no folder of its own, so [`install`] hands the library the game's config files and every read
//! and write an editor makes goes to `config/ldlib2/` beside them.
//!
//! `config_files` is `WorldOnly`, so this cannot be installed in `client_setup` — see
//! [`GameHost::files`](crate::host::GameHost::files), which [`Seam::tick`](crate::seam::Seam::tick) calls on
//! the first tick rather than in [`seam::start`](crate::seam::start).

use std::io::{self, ErrorKind};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ldlib2::utils::files::{DirEntry, FileStore};
use mod_api::{ConfigEntryKind, ConfigFileError, ConfigFiles, ConfigPath, CONFIG_LIST_MAX};

/// Where an editor keeps its files, relative to the game's folder — and where [`ConfigFiles`] roots, which
/// is `config/<mod id>/`. [`EditorStore`](ldlib2::editor::ui::store::EditorStore) is given this as its game.
pub const FOLDER: &str = "config/ldlib2";

/// A [`FileStore`] over the game's [`ConfigFiles`], rooted at [`FOLDER`].
pub struct GameFiles<'a> {
    root: &'a str,
    files: &'a dyn ConfigFiles,
}

impl<'a> GameFiles<'a> {
    /// The game's files, for a folder of its own.
    pub fn new(root: &'a str, files: &'a dyn ConfigFiles) -> Self {
        Self { root, files }
    }

    /// `path` under [`FOLDER`], as a [`ConfigPath`]. `None` outside it, or one it refuses.
    fn path(&self, path: &Path) -> Option<ConfigPath> {
        let text = path.to_string_lossy().replace('\\', "/");
        let inside = text.strip_prefix(self.root)?.trim_start_matches('/');
        ConfigPath::new(inside).ok()
    }

    /// A path [`ConfigFiles`] cannot name.
    fn refused(&self, path: &Path) -> io::Error {
        io::Error::new(
            ErrorKind::InvalidInput,
            format!("{} is not under {}", path.display(), self.root),
        )
    }
}

/// Why [`ConfigFiles`] refused, as an [`io::Error`]. `NotFound` keeps its kind, because
/// [`EditorStore`](ldlib2::editor::ui::store::EditorStore) reads a file that is not there as an empty one.
fn error(error: ConfigFileError) -> io::Error {
    let kind = match error {
        ConfigFileError::NotFound => ErrorKind::NotFound,
        _ => ErrorKind::Other,
    };
    io::Error::new(kind, error.to_string())
}

/// Milliseconds since the epoch, as a [`SystemTime`].
fn epoch(millis: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(millis)
}

impl FileStore for GameFiles<'_> {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let file = self.path(path).ok_or_else(|| self.refused(path))?;
        self.files.read(&file).map_err(error)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let file = self.path(path).ok_or_else(|| self.refused(path))?;
        self.files.write(&file, bytes).map_err(error)
    }

    /// One page at a time, until an empty one ends the walk.
    fn list(&self, directory: &Path) -> Vec<DirEntry> {
        let Some(folder) = self.path(directory) else {
            return Vec::new();
        };
        let mut all = Vec::new();
        let mut after = None;
        while let Ok(page) = self.files.list(&folder, after.as_deref(), CONFIG_LIST_MAX as u32) {
            if page.is_empty() {
                break;
            }
            all.extend(page.iter().map(|entry| DirEntry {
                path: directory.join(&entry.name),
                is_dir: entry.stat.kind == ConfigEntryKind::Folder,
                is_file: entry.stat.kind == ConfigEntryKind::File,
                size: entry.stat.len,
                last_modified: epoch(entry.stat.modified_millis),
            }));
            after = page.last().map(|entry| entry.name.clone());
            if (page.len() as u32) < CONFIG_LIST_MAX as u32 {
                break;
            }
        }
        all
    }

    fn stat(&self, path: &Path) -> Option<DirEntry> {
        let file = self.path(path)?;
        let stat = self.files.stat(&file).ok()??;
        Some(DirEntry {
            path: path.to_path_buf(),
            is_dir: stat.kind == ConfigEntryKind::Folder,
            is_file: stat.kind == ConfigEntryKind::File,
            size: stat.len,
            last_modified: epoch(stat.modified_millis),
        })
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        let file = self.path(path).ok_or_else(|| self.refused(path))?;
        self.files.delete(&file).map_err(error)
    }
}

/// Gives [`FileUtility`](ldlib2::utils::files::FileUtility) the game's files, rooted at [`FOLDER`].
pub fn install(game: &dyn mod_api::ClientHost) {
    let files: Rc<dyn FileStore> = Rc::new(GameFiles::new(FOLDER, game.config_files()));
    ldlib2::utils::files::set_file_store(files);
    log::info!("the library's files are the game's, under {FOLDER}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use ldlib2::utils::files::FileUtility;
    use mod_api::__private::built;
    use mod_api::{ConfigEntry, ConfigStat};
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    /// The game's files, in memory.
    #[derive(Default)]
    struct Files(RefCell<BTreeMap<String, Vec<u8>>>);

    impl ConfigFiles for Files {
        fn read(&self, file: &ConfigPath) -> Result<Vec<u8>, ConfigFileError> {
            self.0
                .borrow()
                .get(file.as_str())
                .cloned()
                .ok_or(ConfigFileError::NotFound)
        }

        fn write(&self, file: &ConfigPath, bytes: &[u8]) -> Result<(), ConfigFileError> {
            self.0
                .borrow_mut()
                .insert(file.as_str().to_owned(), bytes.to_vec());
            Ok(())
        }

        fn list(
            &self,
            folder: &ConfigPath,
            after: Option<&str>,
            limit: u32,
        ) -> Result<Vec<ConfigEntry>, ConfigFileError> {
            let prefix = format!("{}/", folder.as_str());
            let mut names: Vec<String> = self
                .0
                .borrow()
                .keys()
                .filter(|name| name.starts_with(&prefix))
                .map(|name| name[prefix.len()..].to_owned())
                .filter(|name| name.ends_with(".json"))
                .filter(|name| after.is_none_or(|after| name.as_str() > after))
                .collect();
            names.sort();
            names.truncate(limit as usize);
            Ok(names
                .into_iter()
                .map(|name| {
                    let stat = built::ConfigStat {
                        kind: ConfigEntryKind::File,
                        len: 1,
                        modified_millis: 0,
                    };
                    built::ConfigEntry {
                        name,
                        stat: stat.into(),
                    }
                    .into()
                })
                .collect())
        }

        fn stat(&self, path: &ConfigPath) -> Result<Option<ConfigStat>, ConfigFileError> {
            let held = self.0.borrow().contains_key(path.as_str());
            let stat = built::ConfigStat {
                kind: ConfigEntryKind::File,
                len: 1,
                modified_millis: 0,
            };
            Ok(held.then(|| stat.into()))
        }

        fn delete(&self, file: &ConfigPath) -> Result<(), ConfigFileError> {
            self.0
                .borrow_mut()
                .remove(file.as_str())
                .map(|_| ())
                .ok_or(ConfigFileError::NotFound)
        }
    }

    /// An editor's folder, as [`EditorStore`](ldlib2::editor::ui::store::EditorStore) builds it.
    fn under(name: &str) -> PathBuf {
        Path::new(FOLDER)
            .join("ldlib2")
            .join("editor_layouts")
            .join(name)
    }

    #[test]
    fn an_editors_files_go_to_the_games_config_folder() {
        // Leaked, because a thread-local store outlives the call that installs it.
        let game: &'static Files = Box::leak(Box::new(Files::default()));
        let files: Rc<dyn FileStore> = Rc::new(GameFiles::new(FOLDER, game));
        ldlib2::utils::files::set_file_store(Rc::clone(&files));

        // A missing file is `NotFound`, which is what lets an editor read it as an empty one.
        assert_eq!(
            FileUtility::load_json::<serde_json::Value>(&under("a.json"))
                .unwrap_err()
                .kind(),
            ErrorKind::NotFound
        );

        let file = under("layout.ui.json");
        FileUtility::save_json(&file, &serde_json::json!({ "a": 1 })).unwrap();
        assert!(game
            .0
            .borrow()
            .contains_key("ldlib2/editor_layouts/layout.ui.json"));
        assert!(FileUtility::is_file(&file));
        assert!(!FileUtility::is_dir(&file));

        // A listing walks the pages, and a move is a read, a write and a delete.
        let folder = Path::new(FOLDER)
            .join("ldlib2")
            .join("editor_layouts");
        let listed: Vec<_> = FileUtility::list_directory(&folder)
            .iter()
            .map(|entry| entry.path.file_name().unwrap().to_owned())
            .collect();
        assert_eq!(listed, ["layout.ui.json"]);

        let aside = under("layout.ui.json.broken");
        FileUtility::rename(&file, &aside).unwrap();
        assert!(!FileUtility::exists(&file));
        assert!(FileUtility::exists(&aside));

        // A path outside the folder is refused rather than written somewhere else.
        let outside = Path::new("elsewhere").join("a.json");
        assert!(FileUtility::save_json(&outside, &1).is_err());
        assert!(!FileUtility::exists(&outside));
    }
}