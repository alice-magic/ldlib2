//! `AssetSearch` — finds files by name in everything under some folders, on a thread of its own.
//!
//! The thread, its cancelling, and that a new search overtakes the last are [`SearchEngine`]'s. What is here is
//! the walk. What it finds is an [`AssetEntry`], as a folder that is listed has them, so the browser does not
//! ask the disk again.
//!
//! **Deviation.** A folder is gone through in the order of names, so that where a search with too many
//! results ends does not depend on the disk.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::utils::assets::{AssetEntry, AssetFiles};
use crate::utils::search::{ResultSink, SearchEngine};

/// `displayName` — the name without the longest of these suffixes that it ends in, and is not all of it.
pub fn shown_name<'a>(file_name: &'a str, suffixes: &[String]) -> &'a str {
    let names = suffixes
        .iter()
        .filter_map(|suffix| file_name.strip_suffix(suffix.as_str()));
    let names = names.filter(|name| !name.is_empty());
    names.min_by_key(|name| name.len()).unwrap_or(file_name)
}

/// `matches` — whether a file is wanted, by the name it is shown with. `query` is in lower case, and an empty
/// one wants everything.
pub fn is_wanted(entry: &AssetEntry, query: &str, suffixes: &[String]) -> bool {
    let name = entry
        .entry
        .path
        .file_name()
        .map(|name| name.to_string_lossy());
    let name = name.unwrap_or_default();
    let shown = if entry.entry.is_dir {
        &name
    } else {
        shown_name(&name, suffixes)
    };
    shown.to_lowercase().contains(query)
}

/// `run` and `walk` — gives everything that is wanted to `found`, a folder before what is in it, until that
/// says no.
fn walk(
    files: &AssetFiles,
    roots: &[PathBuf],
    is_wanted: &dyn Fn(&AssetEntry) -> bool,
    found: &mut dyn FnMut(AssetEntry) -> bool,
) {
    for root in roots {
        // Links are followed, and one may lead back up.
        let mut seen = HashSet::new();
        let mut is_new = |folder: &Path| {
            // One only a pack has is not on the disk, and leads nowhere else.
            fs::canonicalize(folder).map_or(true, |folder| seen.insert(folder))
        };
        is_new(root);
        let mut open = listed(files, root);
        while let Some(entry) = open.pop() {
            let folder = entry.entry.path.clone();
            let is_open = entry.entry.is_dir && is_new(&folder);
            if is_wanted(&entry) && !found(entry) {
                return;
            }
            if is_open {
                open.extend(listed(files, &folder));
            }
        }
    }
}

/// What is in a folder, the last first.
fn listed(files: &AssetFiles, folder: &Path) -> Vec<AssetEntry> {
    let mut entries = files.list(folder);
    entries.sort_by(|a, b| b.entry.path.cmp(&a.entry.path));
    entries
}

/// `AssetSearch` — a search that is running, or was. Dropping it cancels it.
pub struct AssetSearch {
    engine: SearchEngine<AssetEntry>,
    found: Arc<Mutex<Vec<AssetEntry>>>,
    is_truncated: Arc<AtomicBool>,
}

impl AssetSearch {
    /// `start` — looks for `query` in all of `roots`, which are not among the results themselves, and stops
    /// after `limit`.
    ///
    /// # Errors
    ///
    /// When the system has no thread to spare.
    pub fn start(
        files: &AssetFiles,
        roots: Vec<PathBuf>,
        query: &str,
        suffixes: Vec<String>,
        limit: usize,
    ) -> io::Result<Self> {
        let found = Arc::new(Mutex::new(Vec::new()));
        let is_truncated = Arc::new(AtomicBool::new(false));
        let (files, truncated) = (files.clone(), Arc::clone(&is_truncated));
        let search = move |query: &str, results: &ResultSink<'_, AssetEntry>| {
            let mut count = 0;
            let is_wanted = |entry: &AssetEntry| {
                // Asked for every file, so this is where it hears that nobody listens any more.
                results.is_cancelled() || is_wanted(entry, query, &suffixes)
            };
            walk(&files, &roots, &is_wanted, &mut |entry| {
                if count == limit {
                    truncated.store(true, Ordering::Release);
                    return false;
                }
                count += 1;
                results.accept(entry)
            });
        };
        let store = Arc::clone(&found);
        let mut engine = SearchEngine::new(search, move |entry| {
            store
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(entry);
        });
        engine.search_word(query.to_lowercase())?;
        Ok(Self {
            engine,
            found,
            is_truncated,
        })
    }

    /// `poll` — what was found since the last time.
    pub fn take(&self) -> Vec<AssetEntry> {
        std::mem::take(&mut *self.found.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// `isFinished`. Ask before [`Self::take`], and what that gives is all there was.
    pub fn is_finished(&self) -> bool {
        !self.engine.is_searching()
    }

    /// `isTruncated` — whether there is more than the limit.
    pub fn is_truncated(&self) -> bool {
        self.is_truncated.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::editor::resource::fixture::Folders;

    fn suffixes() -> Vec<String> {
        vec![".color.json".to_owned(), ".json".to_owned()]
    }

    /// Everything that is found, by its path from the folder of the test, and whether there is more.
    fn search(files: &AssetFiles, root: &Path, query: &str, limit: usize) -> (String, bool) {
        let roots = vec![root.to_owned()];
        let search = AssetSearch::start(files, roots, query, suffixes(), limit).unwrap();
        let start = Instant::now();
        while !search.is_finished() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(search.is_finished());
        let found = search.take().into_iter().map(|entry| {
            let path = entry.entry.path.strip_prefix(root).unwrap().to_owned();
            path.to_string_lossy().replace('\\', "/")
        });
        let found: Vec<_> = found.collect();
        assert!(search.take().is_empty());
        (found.join(" "), search.is_truncated())
    }

    #[test]
    fn names_are_searched_as_they_are_shown() {
        assert_eq!(shown_name("a.color.json", &suffixes()), "a");
        assert_eq!(shown_name("a.other.json", &suffixes()), "a.other");
        assert_eq!(shown_name(".color.json", &suffixes()), ".color");
        assert_eq!(shown_name("a.png", &suffixes()), "a.png");
        assert_eq!(shown_name("a.color.json", &[]), "a.color.json");
    }

    #[test]
    fn everything_under_a_folder_is_searched() {
        let folders = Folders::new("search");
        folders.write("Color/red.color.json", "");
        folders.write("Color/deep/dark red.png", "");
        folders.write("b/colorless.txt", "");
        folders.write("red", "");
        let root = folders.path("");
        let find = |query: &str, limit| search(&folders.files, &root, query, limit);
        let all = "Color Color/deep Color/deep/dark red.png Color/red.color.json \
                   b b/colorless.txt red";
        assert_eq!(find("", 99), (all.to_owned(), false));
        let red = "Color/deep/dark red.png Color/red.color.json red";
        assert_eq!(find("RED", 3), (red.to_owned(), false));
        assert_eq!(
            find("red", 2),
            (
                "Color/deep/dark red.png Color/red.color.json".to_owned(),
                true
            )
        );
        // A resource by its name, and a folder by all of it.
        assert_eq!(find("color", 99).0, "Color b/colorless.txt");
        assert_eq!(find("nobody", 99), (String::new(), false));
        let nowhere = search(&folders.files, &folders.path("nowhere"), "", 99);
        assert_eq!(nowhere, (String::new(), false));
    }

    #[test]
    fn what_is_in_a_pack_is_found_once() {
        let folders = Folders::with_pack("search-pack", &["color"]);
        folders.write("pack/demo/a.color.json", "");
        folders.write("pack/demo/b.color.json", "");
        folders.write("ldlib2/assets/demo/b.color.json", "");
        let assets = folders.path("ldlib2/assets");
        let found = search(&folders.packed(), &assets, "", 99);
        assert_eq!(found.0, "demo demo/a.color.json demo/b.color.json");
    }
}
