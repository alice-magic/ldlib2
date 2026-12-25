//! `test.resource.AssetFilesTest`, `AssetMountsTest`, `PackOrderTest`, `DirectFileResolutionTest`,
//! `ConcurrentResourceReadTest` and `ReleasedResourceTest` — which file a resource is read from.
//!
//! What LDLib2's own jar ships is `mod/` here, with the two files of it that Java's tests name.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::rc::Rc;

use ldlib2::editor::browser::files::copy_into;
use ldlib2::editor::resource::{Provider, ResourceKind, ResourcePath};
use ldlib2::utils::assets::{AssetEntry, AssetFiles, AssetLayer, MountError, PackAssets, Place};
use serde_json::json;

use crate::folders::{Folders, colors, number, path_of, touch, write, write_color};

const EXAMPLES: &str = "ldlib2/resources/examples";
const SUFFIX: &str = ".ui.json";

/// A game whose mod ships two examples.
fn shipping() -> Folders {
    let folders = Folders::new();
    for name in ["example_layout", "button"] {
        let file = folders.shipped(&format!("{EXAMPLES}/{name}{SUFFIX}"));
        write(&file, &json!({ "type": "ui", "data": name }).to_string());
    }
    folders
}

/// How a folder lists one of its files.
fn entries(files: &AssetFiles, folder: &Path, file: &Path) -> Vec<AssetEntry> {
    let mut listed = files.list(folder);
    listed.retain(|listed| listed.entry.path == file);
    listed
}

fn read(files: &AssetFiles, file: &Path) -> String {
    fs::read_to_string(files.locate(file).expect("it is somewhere")).unwrap()
}

/// `whatAModShipsIsReadOnlyAndListed`.
#[test]
fn what_a_mod_ships_is_read_only_and_listed() {
    let folders = shipping();
    let files = folders.with_mod(folders.mounts(), &[SUFFIX]);
    let folder = folders.asset(EXAMPLES);
    let file = folder.join("example_layout.ui.json");
    assert!(!file.exists());
    assert_eq!(files.namespaces().collect::<Vec<_>>(), ["ldlib2"]);
    assert!(files.locate(&file).unwrap().is_file() && files.is_packed(&file));
    assert!(files.locate(&folder).unwrap().is_dir());
    // Moved or deleted, these would leave the mod's files behind.
    assert!(files.holds_packed(&folder) && files.holds_packed(folder.parent().unwrap()));
    let listed = entries(&files, &folder, &file);
    assert!(
        listed.len() == 1 && listed[0].packed && listed[0].entry.is_file,
        "{listed:?}"
    );
    assert!(read(&files, &file).contains("example_layout"));
    assert_eq!(files.source_of(&file).as_deref(), Some("the mod"));
    let place = Place {
        namespace: "ldlib2".to_owned(),
        path: "resources/examples".to_owned(),
    };
    assert!(files.packed_folders_holding(SUFFIX).contains(&place));
}

/// `aFileInTheGameFolderLiesOverTheMods`.
#[test]
fn a_file_in_the_game_folder_lies_over_the_mods() {
    let folders = shipping();
    let files = folders.with_mod(folders.mounts(), &[SUFFIX]);
    let folder = folders.asset(EXAMPLES);
    let file = folder.join("button.ui.json");
    let shipped = read(&files, &file);
    write(&file, "mine");
    assert!(!files.is_packed(&file));
    assert_eq!(read(&files, &file), "mine");
    let listed = entries(&files, &folder, &file);
    assert!(listed.len() == 1 && !listed[0].packed, "{listed:?}");
    assert!(files.holds_packed(&folder), "the other is still the mod's");
    fs::remove_file(&file).unwrap();
    assert!(files.is_packed(&file));
    assert_eq!(read(&files, &file), shipped);
}

/// `whatAModShipsCopiesOut` — as any file is; into its own folder, beside it rather than over it.
#[test]
fn what_a_mod_ships_copies_out() {
    let folders = shipping();
    let files = folders.with_mod(folders.mounts(), &[SUFFIX]);
    let folder = folders.asset(EXAMPLES);
    let file = folder.join("example_layout.ui.json");
    let elsewhere = folders.game().join("ldlib2").join("gametest");
    fs::create_dir_all(&elsewhere).unwrap();
    let copy = copy_into(&files, &file, &elsewhere).unwrap();
    assert!(copy.is_file());
    assert_eq!(read(&files, &copy), read(&files, &file));
    let beside = copy_into(&files, &file, &folder).unwrap();
    assert!(beside.is_file() && beside != file, "{beside:?}");
    assert!(files.is_packed(&file), "the copy lies over the mod's");
}

/// `badNamesAreNowhere` — a name no path can hold, as one typed into a file dialog, or a path leaving its
/// namespace.
#[test]
fn bad_names_are_nowhere() {
    let folders = shipping();
    let files = folders.with_mod(folders.mounts(), &[SUFFIX]);
    let typed = folders.asset("ldlib2").join("a?b");
    assert!(files.locate(&typed).is_none() && files.source_of(&typed).is_none());
    let shipped = "resources/examples/button.ui.json";
    for path in [
        "",
        ".",
        "..",
        "resources//examples/button.ui.json",
        &format!("../ldlib2/{shipped}"),
        &format!("resources/../{shipped}"),
    ] {
        assert!(files.find("ldlib2", path).is_none(), "{path:?}");
    }
    assert!(files.find("ldlib2", shipped).is_some());
}

/// `aMountHidesThePacks` — a namespace mounted on a folder is that folder only.
#[test]
fn a_mount_hides_the_packs() {
    let folders = shipping();
    let file = folders.asset(EXAMPLES).join("example_layout.ui.json");
    let shipped = "resources/examples/example_layout.ui.json";
    let mut mounts = folders.mounts();
    let directory = folders.game().join("pack_mounted");
    fs::create_dir_all(&directory).unwrap();
    mounts.mount("ldlib2", &directory, "ldlib2").unwrap();
    let files = folders.with_mod(mounts.clone(), &[SUFFIX]);
    assert!(
        files.find("ldlib2", shipped).is_none(),
        "read from the packs"
    );
    assert_eq!(files.namespaces().count(), 0);
    assert!(files.list(file.parent().unwrap()).is_empty());
    assert!(files.packed_folders_holding(SUFFIX).is_empty());
    assert!(files.locate(&file).is_none() && !files.is_packed(&file));
    assert!(mounts.unmount("ldlib2"));
    assert!(folders.with_mod(mounts, &[SUFFIX]).is_packed(&file));
}

/// `packedStampsHoldStill` and `aReloadIsPickedUp`. There is no `PackAssets.generation`: a file in a layer
/// has a time, and new packs are a new [`PackAssets`]. So what is asked is what those two were for. Looking
/// again finds nothing new, a missing file has no stamp, and the packs of a reload are seen.
#[test]
fn packed_stamps_hold_still_until_there_are_new_packs() {
    let folders = Folders::new();
    write_color(&folders.shipped("ldlib2/colors/red.color.json"), 1);
    let files = folders.with_mod(folders.mounts(), &[".color.json"]);
    let kind = Rc::new(ResourceKind::colors());
    let folder = folders.asset("ldlib2/colors");
    let provider = Provider::folder(&kind, &files, &folder);
    let red = path_of(&files, &folder.join("red.color.json"));
    let stamp = provider.stamp(&red).expect("a stamp");
    assert!(stamp.is_packed && !provider.refresh(), "worked out again");
    assert_eq!(provider.stamp(&red), Some(stamp));
    let blue = path_of(&files, &folder.join("blue.color.json"));
    assert_eq!(provider.stamp(&blue), None);

    write_color(&folders.shipped("ldlib2/colors/blue.color.json"), 2);
    let reloaded = folders.with_mod(folders.mounts(), &[".color.json"]);
    assert_eq!(number(colors(&reloaded).get(&blue)), Some(2));
    assert_eq!(number(colors(&reloaded).get(&red)), Some(1));
}

/// `theTopmostPackWins`. Vanilla has its packs the other way round, and `ResourceHelper.packsTopFirst`
/// turned them: that is the order they are given in here.
#[test]
fn the_topmost_pack_wins() {
    let folders = Folders::new();
    let layer = |name: &str| {
        let root = folders.outside(name);
        write(&root.join("ldlib2_pack_order").join("sample.txt"), name);
        AssetLayer {
            root,
            source: name.to_owned(),
        }
    };
    let files = AssetFiles {
        mounts: folders.mounts(),
        packs: PackAssets::new([layer("high"), layer("low")]),
    };
    let found = files.find("ldlib2_pack_order", "sample.txt").unwrap();
    assert_eq!(fs::read_to_string(found).unwrap(), "high");
}

// ---- mounts ----

/// `referencesResolveThroughTheMount`.
#[test]
fn references_resolve_through_the_mount() {
    let folders = Folders::new();
    let directory = folders.game().join("ldlib2/gametest/mount_resolve");
    let namespace = "ldlib2_mount_resolve";
    let mut mounts = folders.mounts();
    mounts.mount(namespace, &directory, namespace).unwrap();
    let files = folders.mounted(mounts);
    let reference = format!("./ldlib2/assets/{namespace}/sub/sample.color.json");
    let file = directory.join("sub").join("sample.color.json");
    write_color(&file, 0x12_3456);
    let path = ResourcePath::new("file", &reference).unwrap();
    assert_eq!(path.file(&files.mounts).as_deref(), Some(&*file));
    assert_eq!(path.location(), Some((namespace, "sub/sample.color.json")));
    // The browser lists files spelled from its root, a saved reference may be absolute: all one reference.
    assert_eq!(path_of(&files, &file).path(), reference);
    let relative = Path::new("./ldlib2/gametest/mount_resolve/sub/sample.color.json");
    assert_eq!(path_of(&files, relative).path(), reference);
    assert_eq!(number(colors(&files).get(&path)), Some(0x12_3456));
}

/// `aMountedNamespaceHasOneHome` — a reference into it is a file in its mount only, and a mount cannot be in
/// or around the assets or another mount.
#[test]
fn a_mounted_namespace_has_one_home() {
    let folders = Folders::new();
    let namespace = "ldlib2_mount_home";
    let directory = folders.game().join("ldlib2/gametest/mount_home");
    let shadowed = folders.asset(namespace).join("sample.color.json");
    write_color(&shadowed, 1);
    let reference = format!("./ldlib2/assets/{namespace}/sample.color.json");
    let path = ResourcePath::new("file", &reference).unwrap();
    let mut mounts = folders.mounts();
    mounts.mount(namespace, &directory, namespace).unwrap();
    assert_eq!(
        path.file(&mounts),
        Some(directory.join("sample.color.json"))
    );
    let files = folders.mounted(mounts.clone());
    assert_eq!(colors(&files).get(&path), None, "read beside the mount");

    mounts.unmount(namespace);
    assert_eq!(path.file(&mounts), Some(shadowed));
    let files = folders.mounted(mounts.clone());
    assert_eq!(number(colors(&files).get(&path)), Some(1));
    let mut refused = |namespace: &str, directory: &Path| {
        let refused = mounts.mount(namespace, directory, namespace);
        refused.expect_err("such a mount was made")
    };
    let under = folders.asset("elsewhere");
    assert_eq!(refused(namespace, &under), MountError::OverlapsAssets);
    let around = folders.game();
    assert_eq!(refused(namespace, &around), MountError::OverlapsAssets);

    mounts.mount(namespace, &directory, namespace).unwrap();
    let other = "ldlib2_mount_other";
    for place in [&*directory.join("inner"), directory.parent().unwrap()] {
        assert!(mounts.mount(other, place, other).is_err(), "{place:?}");
    }
    let inner = directory.join("inner");
    mounts.mount(namespace, &inner, namespace).unwrap();
    assert!(mounts.get(namespace).unwrap().is_folder(&inner));
}

/// `aMountsFoldersAreProviders` — each folder of a mount holding a kind's files, named after the mount, and
/// the one the asset browser takes for the folder.
#[test]
fn a_mounts_folders_are_providers() {
    let folders = Folders::new();
    let directory = folders.game().join("mount_folders");
    write_color(&directory.join("sub").join("a.color.json"), 1);
    write_color(&directory.join("deeper/inner").join("b.color.json"), 2);
    write(&directory.join("other").join("notes.txt"), "");
    let mut mounts = folders.mounts();
    let namespace = "ldlib2_mount_folders";
    mounts.mount(namespace, &directory, "Folders").unwrap();
    let files = folders.mounted(mounts);
    let colors = colors(&files);
    let providers = colors.providers();
    let own = providers.iter().filter(|provider| {
        let folder = provider.directory();
        folder.is_some_and(|folder| files.mounts.containing(folder).is_some())
    });
    let names: BTreeSet<_> = own.map(|provider| provider.name()).collect();
    let expected = ["Folders/deeper/inner", "Folders/sub"].map(str::to_owned);
    assert_eq!(names, BTreeSet::from(expected));
    let sub = colors.provider_of(&directory.join("sub")).unwrap();
    assert_eq!(sub.name(), "Folders/sub");
    let reference = format!("./ldlib2/assets/{namespace}/sub/a.color.json");
    let path = ResourcePath::new("file", &reference).unwrap();
    assert!(sub.can_add() && sub.is_writable(&path));
    assert!(colors.entries().iter().any(|entry| entry.path == path));
}

/// `aProviderOverAMountComesBackToIt` — one added by hand is saved as the namespace spells it and comes back
/// to the mount's folder; and once the folder has a provider of its own, not twice.
#[test]
fn a_provider_over_a_mount_comes_back_to_it() {
    let folders = Folders::new();
    let namespace = "ldlib2_mount_saved";
    let directory = folders.game().join("mount_saved");
    let (empty, full) = (directory.join("empty"), directory.join("full"));
    fs::create_dir_all(&empty).unwrap();
    let mut mounts = folders.mounts();
    mounts.mount(namespace, &directory, namespace).unwrap();
    let files = folders.mounted(mounts);
    let kind = Rc::new(ResourceKind::colors());
    let saved = Provider::folder(&kind, &files, &empty).saved().unwrap();
    let reference = format!("./ldlib2/assets/{namespace}/empty");
    assert_eq!(saved["location"], json!(reference));
    let restored = Provider::load(&kind, &files, &saved).unwrap();
    assert!(restored.is_folder(&empty), "{:?}", restored.directory());

    // Nothing is in either when they are added.
    let library = colors(&files);
    assert!(library.add_folder(&empty).unwrap().is_some());
    assert!(library.add_folder(&full).unwrap().is_some());
    write_color(&full.join("a.color.json"), 1);
    let again = colors(&files);
    let custom = &again.providers()[again.built_in_count()..];
    assert_eq!(custom.len(), 1, "the built-in one covers the other");
    assert!(custom[0].is_folder(&empty));
    assert!(again.provider_of(&full).is_some());
}

// ---- files of no provider ----

/// A colour in a folder no provider covers.
fn direct(color: i32) -> (Folders, Rc<AssetFiles>, ResourcePath, std::path::PathBuf) {
    let folders = Folders::new();
    let files = folders.files();
    let file = folders
        .game()
        .join("ldlib2/gametest/direct/sample.color.json");
    write_color(&file, color);
    let path = path_of(&files, &file);
    (folders, files, path, file)
}

/// `resolvesFileOutsideAnyProvider` and `listAllResourcesUnaffected` — it is read, and listed nowhere.
#[test]
fn a_file_of_no_provider_is_read_and_not_listed() {
    let (_folders, files, path, _) = direct(0x12_3456);
    assert!(path.path().starts_with("./"), "{path}");
    let colors = colors(&files);
    let before = colors.entries().len();
    assert_eq!(number(colors.get(&path)), Some(0x12_3456));
    assert_eq!(colors.entries().len(), before);
}

/// `rejectsWrongTypeEnvelope`.
#[test]
fn a_file_that_says_it_is_something_else_is_not_read() {
    let (_folders, files, path, file) = direct(0);
    write(&file, r#"{ "type": "texture", "data": 1193046 }"#);
    assert_eq!(colors(&files).get(&path), None);
}

/// `rejectsOutsideGameDir` — paths come from project data, that can come from anywhere.
#[test]
fn a_file_outside_the_game_is_not_read() {
    let folders = Folders::new();
    let file = folders.outside("sample.color.json");
    write_color(&file, 0x12_3456);
    let files = folders.files();
    let colors = colors(&files);
    assert_eq!(colors.get(&path_of(&files, &file)), None);
    let climbing = ResourcePath::new("file", "./../elsewhere/sample.color.json").unwrap();
    assert_eq!(colors.get(&climbing), None);
}

/// `picksUpExternalEdits` and `negativeCacheDoesNotBlockCreation` — also when there was nothing at first.
#[test]
fn a_file_changed_or_made_outside_is_read_after_a_refresh() {
    let (_folders, files, path, file) = direct(1);
    let colors = colors(&files);
    assert_eq!(number(colors.get(&path)), Some(1));
    write_color(&file, 2);
    colors.refresh();
    assert_eq!(number(colors.get(&path)), Some(2));

    let new = path_of(&files, &file.with_file_name("new.color.json"));
    assert_eq!(colors.get(&new), None);
    write_color(&file.with_file_name("new.color.json"), 7);
    colors.refresh();
    assert_eq!(number(colors.get(&new)), Some(7));
}

/// `registeredProviderStillWins` — what a provider has read is not what happens to be on the disk.
#[test]
fn a_provider_comes_before_the_file() {
    let (_folders, files, path, file) = direct(111);
    let colors = colors(&files);
    let provider = Provider::folder(&colors.kind, &files, file.parent().unwrap());
    colors.add(provider);
    assert_eq!(number(colors.get(&path)), Some(111));
    write_color(&file, 222);
    // As long as the one before, and maybe written in the same moment.
    touch(&file, 10);
    assert_eq!(number(colors.get(&path)), Some(111));
    colors.refresh();
    assert_eq!(number(colors.get(&path)), Some(222), "it looked again");
}

/// `unlistedProviderMapsValueToPath`, but for the way back from a value. In Java what is dragged is the value,
/// and where it is dropped its path is looked up by its identity. Here the path is dragged along
/// (`ResourceKind::payload`), for a value has no identity. What is left: an unlisted provider is where a value
/// comes from, is not listed, does not make a view of the providers stale, and is forgotten.
#[test]
fn an_unlisted_provider_is_asked_and_not_listed() {
    let (_folders, files, path, file) = direct(4242);
    let colors = colors(&files);
    let (before, version) = (colors.entries().len(), colors.version());
    let provider = Provider::folder(&colors.kind, &files, file.parent().unwrap());
    let value = provider.get(&path).unwrap();
    colors.know(&provider);
    let found = colors.get(&path).unwrap();
    assert!(Rc::ptr_eq(&found, &value), "read a second time");
    assert_eq!(
        (colors.entries().len(), colors.version()),
        (before, version)
    );
    drop(provider);
    assert!(!Rc::ptr_eq(&colors.get(&path).unwrap(), &value));
}

/// `providersVersionMovesOnAddAndRemove`. Adding one again is not a change, and for that `add_folder` is asked:
/// `add` takes whatever it is given.
#[test]
fn the_version_moves_when_there_is_a_provider_more_or_less() {
    let folders = Folders::new();
    let colors = colors(&folders.files());
    let folder = folders.game().join("ldlib2/gametest/direct_version");
    let start = colors.version();
    let provider = colors.add_folder(&folder).unwrap().unwrap();
    let added = colors.version();
    assert_ne!(added, start);
    assert!(colors.add_folder(&folder).unwrap().is_none());
    assert_eq!(colors.version(), added);
    assert!(colors.remove(&provider).unwrap());
    assert_ne!(colors.version(), added);
}

// ---- one value for everybody ----

/// `racingReadsOfAProviderShareOneValue` and `racingReadsOfADirectFileShareOneValue`. Nobody races: a library
/// is `Rc`s, and the compiler keeps it on its thread. What the races were for is that everybody has the same.
#[test]
fn everybody_who_reads_a_file_has_the_same_value() {
    let (_folders, files, path, file) = direct(0x12_3456);
    let colors = colors(&files);
    let provider = Provider::folder(&colors.kind, &files, file.parent().unwrap());
    for read in [
        &(|| provider.get(&path)) as &dyn Fn() -> Option<Rc<serde_json::Value>>,
        &|| colors.get(&path),
    ] {
        let first = read().unwrap();
        assert_eq!(*first, json!(0x12_3456));
        assert!((0..8).all(|_| Rc::ptr_eq(&read().unwrap(), &first)));
    }
}

/// `readsAlongsideScansAndRewrites`, one after the other: 16 files, 50 rounds, and the last write is read. One
/// that is torn in the middle of a write is broken until it is whole again.
#[test]
fn reads_between_scans_and_rewrites() {
    const VALUE: i32 = 0x12_3456;
    let (_folders, files, _, file) = direct(0);
    fs::remove_file(&file).unwrap();
    let all: Vec<_> = (0..16)
        .map(|i| file.with_file_name(format!("sample{i}.color.json")))
        .collect();
    for (file, i) in all.iter().zip(0..) {
        write_color(file, VALUE + i);
    }
    let kind = Rc::new(ResourceKind::colors());
    let provider = Provider::folder(&kind, &files, file.parent().unwrap());
    let get = |file: &Path| number(provider.get(&path_of(&files, file)));
    for round in 0..50 {
        let file = &all[round % all.len()];
        write(file, r#"{ "type": "col"#);
        touch(file, 100 + round as u64);
        assert!(provider.refresh());
        assert_eq!(get(file), None, "torn");
        write_color(file, VALUE + 100 + round as i32);
        touch(file, round as u64);
        assert!(provider.refresh());
        assert!(all.iter().all(|file| get(file).is_some()));
    }
    assert_eq!(get(&all[49 % 16]), Some(i64::from(VALUE) + 149));
}

/// `aReadRacingASaveDoesNotKeepTheOldValue`, and `aSaveOverAReleasedResourceIsWhatIsRead` but for the release:
/// what is saved is what is read, from then on and by everybody, and nothing once it is removed.
#[test]
fn a_save_is_what_is_read() {
    let (_folders, files, path, file) = direct(0x65_4321);
    let colors = colors(&files);
    for round in 1..=50 {
        assert!(colors.get(&path).is_some());
        colors.set(&path, json!(round)).unwrap();
        assert_eq!(number(colors.get(&path)), Some(round));
    }
    let provider = Provider::folder(&colors.kind, &files, file.parent().unwrap());
    colors.know(&provider);
    let held = colors.get(&path).unwrap();
    colors.set(&path, json!(51)).unwrap();
    let saved = colors.get(&path).unwrap();
    assert_eq!((held.as_i64(), saved.as_i64()), (Some(50), Some(51)));
    assert!(Rc::ptr_eq(&provider.get(&path).unwrap(), &saved));
    provider.remove(&path).unwrap();
    colors.refresh();
    assert_eq!(colors.get(&path), None);
}
