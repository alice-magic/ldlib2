//! `AssetSearchTest` — files found by the names they are shown with.
//!
//! `runNow` does it on the calling thread, for the tests. There is only the thread here, so each of them waits,
//! which is `runsOffTheCallingThreadAndFindsTheSame`.
//!
//! `cancel` is to drop it. That a search which nobody waits for ends is in `utils::search`, whose thread it is.
//! What Java's test asserts besides, that it found no more than there was, can then not be asked.
//!
//! Not repeated from `editor::browser::search`: the longest ending is what a name is shown without, case does not
//! matter, the whole tree is walked and not its root, and there is a limit.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ldlib2::editor::browser::search::{AssetSearch, is_wanted};
use ldlib2::utils::assets::AssetEntry;

use crate::files::{TempDir, folder, write};

/// "Two types where one extension ends with the other, as in the real set of resource types."
fn suffixes() -> Vec<String> {
    let suffixes = [".graph.nbt", ".test_graph.nbt", ".texture.nbt"];
    suffixes.map(str::to_owned).to_vec()
}

/// All that is found, and whether there is more.
#[track_caller]
fn search(temp: &TempDir, roots: &[PathBuf], query: &str, limit: usize) -> (Vec<AssetEntry>, bool) {
    let files = temp.assets(Vec::new(), &[]);
    let search = AssetSearch::start(&files, roots.to_vec(), query, suffixes(), limit).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !search.is_finished() {
        assert!(Instant::now() < deadline, "the search never finished");
        std::thread::sleep(Duration::from_millis(1));
    }
    (search.take(), search.is_truncated())
}

fn name(entry: &AssetEntry) -> String {
    let name = entry.entry.path.file_name().unwrap();
    name.to_string_lossy().into_owned()
}

/// `walksEveryRootButNoneOfThem` and `theLimitStopsTheLaterRootsToo`.
#[test]
fn several_folders_are_one_search_with_one_limit() {
    let temp = TempDir::new();
    let roots = ["match_game", "match_mounted"].map(|name| folder(temp.path(name)));
    write(&temp.path("match_game/a_match.texture.nbt"), "");
    write(
        &temp.path("match_mounted/match_inner/b_match.texture.nbt"),
        "",
    );
    let (found, is_truncated) = search(&temp, &roots, "match", 100);
    let names: BTreeSet<_> = found.iter().map(name).collect();
    let expected = ["a_match.texture.nbt", "b_match.texture.nbt", "match_inner"];
    assert_eq!(names, expected.map(str::to_owned).into());
    assert!(!is_truncated);

    let (found, is_truncated) = search(&temp, &roots, "match", 1);
    let names: Vec<_> = found.iter().map(name).collect();
    assert_eq!(names, ["a_match.texture.nbt"], "nothing of the second");
    assert!(is_truncated);
}

/// `hitsCarryTheAttributesOfTheWalk`, and that of `matchesTheShownNameIgnoringCase` which is about a folder: it is
/// shown with all of its name.
#[test]
fn what_is_found_says_what_it_is() {
    let temp = TempDir::new();
    folder(temp.path("old.texture.nbt"));
    write(&temp.path("file_a.texture.nbt"), "12345");
    let (found, _) = search(&temp, &[temp.path("")], "", 100);
    let [file, old] = &found[..] else {
        panic!("{found:?}");
    };
    assert!(file.entry.is_file && !file.entry.is_dir && !file.packed);
    assert_eq!(file.entry.size, 5);
    let modified = fs::metadata(&file.entry.path).unwrap().modified().unwrap();
    assert_eq!(file.entry.last_modified, modified);
    assert!(old.entry.is_dir);

    assert!(is_wanted(old, "texture", &suffixes()));
    assert!(!is_wanted(file, "texture", &suffixes()));
    assert!(is_wanted(file, "", &suffixes()));
}
