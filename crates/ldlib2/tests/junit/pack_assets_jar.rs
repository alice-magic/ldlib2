//! `PackAssetsJarTest` — what a mod ships, by the names its files have: with capitals, spaces and Chinese, "none of
//! which a pack hands out".
//!
//! # What a jar is here
//!
//! A folder. This crate reads no zip, and the header of `utils::assets` says who does: the host unpacks the
//! `assets` of a jar and passes that as an [`AssetLayer`]. Java's test has every question twice, for a mod is "a jar
//! once installed and a folder in its dev run, and both have to give the same answers". Here both are the second,
//! and that they agree cannot be otherwise.
//!
//! What goes with the first is what only a jar has. That `bad?name.nbt` in one is left out is up to whoever unpacks
//! it, and no such file can be made here to ask. That a name in a jar is exact, so that `a_tpose` does not find
//! `A_TPose`, depends on the disk the jar was unpacked to: on Windows it is found, as it is in a dev run of Java's.
//! It would catch a reference that works for its author and for nobody on Linux.
//!
//! Not repeated: `whatADiskCannotHoldIsNoFilePath`, which is `a_file_path_is_one_any_disk_could_hold`, and
//! `aPathNeverLeavesItsNamespace`, which is `bad_names_and_ways_out_are_nowhere`.

use std::fs;

use ldlib2::utils::assets::{AssetFiles, AssetLayer};

use crate::files::{TempDir, write};

const ANIMATION: &str = "cache/uuid/animation/A_TPose.es_animation.nbt";
const MATERIAL: &str = "cache/uuid/material/材质.es_material.nbt";
const IN_SPACED_FOLDER: &str = "Boss 技能/hit.es_prefab.nbt";
const IMAGE: &str = "textures/block.png";

/// A mod with these files, each with its own path in it, so that what is read says what it is.
fn shipped(temp: &TempDir) -> AssetFiles {
    for path in [ANIMATION, MATERIAL, IN_SPACED_FOLDER, IMAGE] {
        write(&temp.path("jar/demo").join(path), path);
    }
    let layer = AssetLayer {
        root: temp.path("jar"),
        source: "demo.jar".to_owned(),
    };
    temp.assets(vec![layer], &[".es_animation.nbt"])
}

/// What a folder of the mod has in it: folders, and files.
fn listed(files: &AssetFiles, path: &str) -> [Vec<String>; 2] {
    let folder = files.mounts.directory_of("demo").unwrap();
    let names = |is_dir| {
        let entries = files.list(&folder.join(path)).into_iter();
        let own = entries.filter(|own| own.packed && own.entry.is_dir == is_dir);
        let name = own.map(|own| own.entry.path.file_name().unwrap().to_owned());
        let mut names: Vec<_> = name.map(|name| name.into_string().unwrap()).collect();
        names.sort_unstable();
        names
    };
    [names(true), names(false)]
}

/// `aJarListsAndReadsNamesNoPackHandsOut` and `aModsFolderInItsDevRunGivesTheSameAnswers`.
#[test]
fn every_file_is_listed_and_read_by_its_own_name() {
    let temp = TempDir::new();
    let files = shipped(&temp);
    let nothing: [&str; 0] = [];
    let [folders, own] = listed(&files, "");
    assert_eq!(folders, ["Boss 技能", "cache", "textures"]);
    assert_eq!(own, nothing);
    for (folder, file) in [
        ("cache/uuid/animation", "A_TPose.es_animation.nbt"),
        ("cache/uuid/material", "材质.es_material.nbt"),
        ("Boss 技能", "hit.es_prefab.nbt"),
    ] {
        assert_eq!(listed(&files, folder), [vec![], vec![file.to_owned()]]);
    }
    for path in [ANIMATION, MATERIAL, IN_SPACED_FOLDER, IMAGE] {
        let file = files.find("demo", path).unwrap();
        assert_eq!(fs::read_to_string(file).unwrap(), path);
    }
    assert_eq!(files.find("demo", "cache"), None, "a folder is no file");
}

/// `addSuffixes`: whatever a file ends in from its first dot on can be asked for, and where such files are.
#[test]
fn a_mod_is_known_by_the_endings_of_its_files() {
    let temp = TempDir::new();
    let files = shipped(&temp);
    for (suffix, folder) in [
        (".es_animation.nbt", "cache/uuid/animation"),
        (".es_material.nbt", "cache/uuid/material"),
        (".es_prefab.nbt", "Boss 技能"),
        (".png", "textures"),
    ] {
        let places = files.packed_folders_holding(suffix);
        let paths: Vec<_> = places.iter().map(|place| &*place.path).collect();
        assert_eq!(paths, [folder], "{suffix}");
    }
}
