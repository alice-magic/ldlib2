//! `test.resource.ResourcePathMigrationTest` — a reference saved in a project, and the same file as a panel
//! lists it, are one name; also when it was saved long ago or on another machine.

use std::path::Path;
use std::rc::Rc;

use ldlib2::editor::resource::{Provider, ResourceKind, ResourcePath};
use serde_json::{from_value, json, to_value};

use crate::folders::{Folders, path_of};

const FILE: &str = "ldlib2/resources/global/x.color.json";
const CANONICAL: &str = "./ldlib2/assets/ldlib2/resources/global/x.color.json";
const FOREIGN: &str = "/some/other/machine/ldlib2/assets/ldlib2/resources/global/x.color.json";

fn named(path: &str) -> ResourcePath {
    ResourcePath::new("file", path).unwrap()
}

/// `absoluteUnderGameDirCollapses`, `foreignAbsoluteCollapses`, `identityIsStable` and
/// `toResourceLocationStillDerives`.
#[test]
fn a_file_has_one_name_however_it_was_saved() {
    let folders = Folders::new();
    let files = folders.files();
    let file = folders.asset(FILE);
    let path = path_of(&files, &file);
    assert_eq!(path.path(), CANONICAL);
    for spelled in [FOREIGN, CANONICAL, file.to_str().unwrap()] {
        assert_eq!(named(spelled), path, "{spelled}");
        assert_eq!(named(spelled).file(&files.mounts).as_ref(), Some(&file));
    }
    let location = ("ldlib2", "resources/global/x.color.json");
    assert_eq!(path.location(), Some(location));
}

/// `outsideGameDirUnchanged` and `idempotent`.
#[test]
fn a_file_outside_the_game_keeps_its_whole_path() {
    let folders = Folders::new();
    let files = folders.files();
    let outside = folders.outside("x.color.json");
    let path = path_of(&files, &outside);
    assert!(!path.path().starts_with("./"), "{path}");
    assert_eq!(path.path(), outside.to_str().unwrap().replace('\\', "/"));
    assert_eq!(path.file(&files.mounts), Some(outside));
    for once in [path, named(CANONICAL), named(FOREIGN)] {
        assert_eq!(named(once.path()), once);
    }
}

/// `resolveFileRoundTrip` — a provider takes back the path it made, by its text.
#[test]
fn a_provider_knows_its_own_path_by_its_text() {
    let folders = Folders::new();
    let files = folders.files();
    let folder = folders.asset("ldlib2/resources/global");
    let kind = Rc::new(ResourceKind::colors());
    let provider = Provider::folder(&kind, &files, &folder);
    let path = provider.path_for("round_trip").unwrap();
    let again = named(path.path());
    let file = provider.file_of(&again).expect("it is in the folder");
    assert_eq!(file.parent(), Some(&*folder));
}

/// `providerNbtRoundTrip` — also what version 1 wrote, without `./`, and what was written before that, whole.
#[test]
fn a_provider_is_found_again_from_whatever_version_saved_it() {
    let folders = Folders::new();
    let files = folders.files();
    let kind = Rc::new(ResourceKind::colors());
    let inside = folders.asset("ldlib2/resources/global");
    let outside = folders.outside("colors");
    let saved = |folder: &Path| Provider::folder(&kind, &files, folder).saved().unwrap();
    for (saved, folder) in [
        (saved(&inside), &inside),
        (saved(&outside), &outside),
        (
            json!({
                "name": "global",
                "location": "ldlib2/assets/ldlib2/resources/global",
                "_version": 1,
            }),
            &inside,
        ),
        (
            json!({ "name": "global", "location": inside.to_str().unwrap().replace('\\', "/") }),
            &inside,
        ),
    ] {
        let restored = Provider::load(&kind, &files, &saved).unwrap();
        assert_eq!(restored.directory(), Some(&**folder), "{saved}");
        assert_eq!(json!(restored.name()), saved["name"]);
    }
}

/// `legacyCodecsStillDecode` — all three layouts, and only one is written.
#[test]
fn every_layout_a_reference_was_saved_in_is_read() {
    let folders = Folders::new();
    let whole = folders.asset(FILE).to_str().unwrap().replace('\\', "/");
    let expected = path_of(&folders.files(), &folders.asset(FILE));
    for saved in [
        json!(format!("file({whole})")),
        json!({ "type": "file", "path": whole }),
        json!({ "built-in": false, "path": whole }),
    ] {
        let read: ResourcePath = from_value(saved.clone()).unwrap();
        assert_eq!(read, expected, "{saved}");
    }
    assert_eq!(
        to_value(&expected).unwrap(),
        json!(format!("file({CANONICAL})"))
    );
}
