//! `utils::assets` — which file a name is, over mounts and packs.
//!
//! A lookup asks the disk whether the file is there, so all but the first case depend on the file system.

mod harness;

use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};

use ldlib2::utils::assets::{AssetFiles, AssetLayer, AssetMounts, PackAssets};

const LAYERS: usize = 8;
const FILES: usize = 100;

/// [`LAYERS`] packs, each with [`FILES`] files that only it has.
fn write_packs(root: &Path) -> std::io::Result<Vec<AssetLayer>> {
    let mut layers = Vec::new();
    for layer in 0..LAYERS {
        let assets = root.join(format!("pack{layer}"));
        let textures = assets.join("mymod/textures");
        fs::create_dir_all(&textures)?;
        for file in 0..FILES {
            fs::write(textures.join(format!("l{layer}_{file}.png")), [])?;
        }
        layers.push(AssetLayer {
            root: assets,
            source: format!("pack{layer}"),
        });
    }
    Ok(layers)
}

fn main() -> std::io::Result<()> {
    // Of this run alone, in the target folder, so that removing it takes nothing else along.
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("assets-{}", std::process::id()));
    let layers = write_packs(&root)?;
    let mut mounts = AssetMounts::new(&root.join("game"));
    for index in 0..100 {
        let namespace = format!("mounted{index}");
        let folder = root.join("mounts").join(&namespace);
        mounts.mount(&namespace, &folder, &namespace).expect("no two overlap");
    }
    let files = AssetFiles {
        mounts,
        packs: PackAssets::new(layers.clone()),
    };
    let find = |path: &str| files.find("mymod", black_box(path));
    let last = format!("textures/l{}_7.png", LAYERS - 1);
    assert!(find("textures/l0_7.png").is_some() && find(&last).is_some());
    assert!(find("textures/none.png").is_none());

    harness::header("utils::assets, per call");
    harness::case("A reference is resolved among 100 mounts, without the disk", 1, || {
        files.mounts.resolve(black_box("./ldlib2/assets/mounted50/textures/a.png"))
    });
    harness::case(&format!("A file is found in the top one of {LAYERS} packs"), 1, || find("textures/l0_7.png"));
    harness::case(&format!("A file is found in the last one of {LAYERS} packs"), 1, || find(&last));
    harness::case(&format!("A file is found in none of {LAYERS} packs"), 1, || find("textures/none.png"));
    harness::case(&format!("{LAYERS} packs with {FILES} files each are indexed"), 1, || {
        PackAssets::new(layers.iter().cloned())
    });
    fs::remove_dir_all(&root)
}
