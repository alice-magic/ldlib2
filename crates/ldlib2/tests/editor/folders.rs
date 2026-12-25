//! What a test in Java does with `LDLib2.getAssetsDir()`: a game directory, that is gone afterwards.
//!
//! In Java every test writes into the one game that runs, and deletes what it wrote. A game directory is a
//! value here, so each has one of its own, and two tests cannot meet.

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use ldlib2::editor::resource::{ResourceKind, ResourceLibrary, ResourcePath};
use ldlib2::utils::assets::{AssetFiles, AssetLayer, AssetMounts, PackAssets};
use serde_json::{Value, json};
use uuid::Uuid;

/// A folder in that of the system, with a game in `game` and what a mod ships in `mod`.
pub struct Folders {
    dir: PathBuf,
}

impl Drop for Folders {
    fn drop(&mut self) {
        // Nobody misses what cannot be deleted: it is in the folder for such things.
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Folders {
    pub fn new() -> Self {
        let name = format!("ldlib2-tests-editor-{}", Uuid::new_v4());
        let dir = std::env::temp_dir().join(name);
        fs::create_dir_all(dir.join("game")).unwrap();
        Self { dir }
    }

    /// `Platform.getGamePath()`.
    pub fn game(&self) -> PathBuf {
        self.dir.join("game")
    }

    /// A file that is in no game.
    pub fn outside(&self, path: &str) -> PathBuf {
        self.dir.join("elsewhere").join(path)
    }

    /// `new File(LDLib2.getAssetsDir(), path)`.
    pub fn asset(&self, path: &str) -> PathBuf {
        let assets = self.game().join("ldlib2").join("assets");
        path.split('/')
            .fold(assets, |folder, name| folder.join(name))
    }

    /// The same file as [`Self::asset`], in the mod.
    pub fn shipped(&self, path: &str) -> PathBuf {
        let assets = self.dir.join("mod");
        path.split('/')
            .fold(assets, |folder, name| folder.join(name))
    }

    pub fn mounts(&self) -> AssetMounts {
        AssetMounts::new(&self.game())
    }

    /// The game alone.
    pub fn files(&self) -> Rc<AssetFiles> {
        self.mounted(self.mounts())
    }

    pub fn mounted(&self, mounts: AssetMounts) -> Rc<AssetFiles> {
        let packs = PackAssets::default();
        Rc::new(AssetFiles { mounts, packs })
    }

    /// The game over what the mod ships at this moment, listed for its files with these endings.
    pub fn with_mod(&self, mounts: AssetMounts, suffixes: &[&str]) -> Rc<AssetFiles> {
        let mut packs = PackAssets::new([AssetLayer {
            root: self.dir.join("mod"),
            source: "the mod".to_owned(),
        }]);
        for suffix in suffixes {
            packs.register_suffix(suffix);
        }
        Rc::new(AssetFiles { mounts, packs })
    }
}

/// `writeResource`, for a colour.
pub fn write_color(file: &Path, color: i32) {
    write(file, &json!({ "type": "color", "data": color }).to_string());
}

pub fn write(file: &Path, text: &str) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

/// `file.setLastModified(…)`: so many seconds from now, for a clock may stand still between two writes.
pub fn touch(file: &Path, seconds: u64) {
    let file = fs::File::options().write(true).open(file).unwrap();
    let time = SystemTime::now() + Duration::from_secs(seconds);
    file.set_modified(time).unwrap();
}

/// `new ResourceInstance<>(ColorsResource.INSTANCE)`.
pub fn colors(files: &Rc<AssetFiles>) -> Rc<ResourceLibrary> {
    ResourceLibrary::new(ResourceKind::colors(), files)
}

/// `new FilePath(file)`.
#[track_caller]
pub fn path_of(files: &AssetFiles, file: &Path) -> ResourcePath {
    ResourcePath::of_file(&files.mounts, file).unwrap()
}

/// What a resource says, as a number.
pub fn number(value: Option<Rc<Value>>) -> Option<i64> {
    value?.as_i64()
}
