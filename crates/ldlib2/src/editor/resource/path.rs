//! `IResourcePath`, `BuiltinPath`, `FilePath` and `ResourceProviderType` — how a project says which
//! resource it means.
//!
//! An interface with two records in Java, and a registry of provider types to tell them apart by. The
//! registry has two entries, and a style can only name those. So it is an enum, [`ResourcePath`], and
//! the type of a provider is which of the two it is.
//!
//! # One name for one file
//!
//! A project is saved with these, and opened on another machine. A file is therefore named from the game
//! directory, `./ldlib2/assets/…`, whichever way it was reached, and a file in a mounted namespace as
//! part of that namespace. [`ResourcePath::of_file`] and [`ResourcePath::file`] are the two directions,
//! and both ask [`AssetMounts`] where things are. In Java that is a global, so there a path has its
//! `File` in it. Here it is asked for.
//!
//! # Deviations
//!
//! - A reference that starts at the game directory and climbs out of it names no file. Java opens it.
//!   Projects come from other people.
//! - `isValidPath` alone lets `..` through. A location here is also a path that stays where it is.

use std::fmt::{self, Display};
use std::path::{Path, PathBuf};

use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::gui::ui::style::values::{Texture, TextureShape, identifier};
use crate::utils::assets::{ASSETS_PREFIX, AssetMounts, is_file_path, normalize, relative, spell};

/// `BuiltinResourceProvider.TYPE.getTypeName()`.
pub const BUILT_IN: &str = "built-in";
/// `FileResourceProvider.TYPE.getTypeName()`.
pub const FILE: &str = "file";
/// What locations were saved as once. They are read as files.
const PACK: &str = "pack";
/// What the folders of all namespaces are in, however a path gets there.
const ASSETS_MARK: &str = "ldlib2/assets/";

/// `IResourcePath` — which resource, written `built-in(ui-mc:RECT)` or `file(./ldlib2/assets/…)`.
///
/// Its serde form is that text. The two objects older versions wrote are read, too.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ResourcePath {
    /// `BuiltinPath` — `provider:name`.
    BuiltIn(String),
    /// `FilePath` — from the game directory, `./…`; a location, `assets/<namespace>/…`; or for a file
    /// that is in neither, the whole path.
    File(String),
}

/// `FilePath.normalizePath`.
fn tidy(path: &str) -> String {
    let path = path.replace('\\', "/");
    // On Windows what begins with two is on another machine. Java makes that a path on this one.
    let is_remote = cfg!(windows) && path.starts_with("//");
    let names = path.split('/').filter(|name| !name.is_empty());
    let names: Vec<_> = names.collect();
    let start = match path.starts_with('/') {
        _ if is_remote => "//",
        true => "/",
        false => "",
    };
    format!("{start}{}", names.join("/"))
}

/// `ResourceLocation.isValidPath` and `isValidNamespace`, of something that is also a file.
pub fn is_location(namespace: &str, path: &str) -> bool {
    is_file_path(namespace)
        && is_file_path(path)
        && identifier(&format!("{namespace}:{path}")).is_some()
}

impl ResourcePath {
    /// `ResourceProviderType.createFullPath`, by the name of the type. `None` for a type there is none of,
    /// and for no path.
    pub fn new(provider: &str, path: &str) -> Option<Self> {
        if path.is_empty() {
            return None;
        }
        match provider {
            BUILT_IN if path.contains(':') => Some(Self::BuiltIn(path.to_owned())),
            BUILT_IN => Some(Self::BuiltIn(format!("{BUILT_IN}:{path}"))),
            FILE => Some(Self::File(Self::portable(path))),
            PACK => {
                let (namespace, path) = path.split_once(':').unwrap_or(("minecraft", path));
                Self::of_location(namespace, path)
            }
            _ => None,
        }
    }

    /// What `toGameRelative` can do without knowing where the game is: a whole path from another machine
    /// is that of the same file here.
    fn portable(path: &str) -> String {
        let path = tidy(path);
        if path.starts_with("./") || path.starts_with("assets/") {
            return path;
        }
        match path.find(ASSETS_MARK) {
            Some(at) => format!("./{}", &path[at..]),
            None => path,
        }
    }

    /// `new FilePath(file)` and `toGameRelative`. A relative path is relative to the game directory.
    /// `None` when it is not text.
    pub fn of_file(mounts: &AssetMounts, file: &Path) -> Option<Self> {
        if let Some(mounted) = mounts.to_asset_path(file) {
            return Some(Self::File(mounted));
        }
        let file = normalize(&mounts.game().join(file));
        let inside = relative(&file, mounts.game()).filter(|rest| !rest.as_os_str().is_empty());
        match inside {
            Some(rest) => Some(Self::File(format!("./{}", spell(rest)?))),
            None => Some(Self::File(tidy(file.to_str()?))),
        }
    }

    /// `new FilePath(location)`. `None` when it cannot be one.
    pub fn of_location(namespace: &str, path: &str) -> Option<Self> {
        is_location(namespace, path).then(|| Self::File(format!("assets/{namespace}/{path}")))
    }

    /// `UIResourceTexture.getResourcePath` — the resource a texture stands for, if it does.
    pub fn of_texture(texture: &Texture) -> Option<Self> {
        match &texture.shape {
            TextureShape::Resource { provider, path } => Self::new(provider, path),
            _ => None,
        }
    }

    /// `new UIResourceTexture(path)`.
    pub fn texture(&self) -> Texture {
        Texture {
            shape: TextureShape::Resource {
                provider: self.provider().to_owned(),
                path: self.path().to_owned(),
            },
            ..Texture::default()
        }
    }

    /// `parse` — reads what [`Display`] writes.
    pub fn parse(text: &str) -> Option<Self> {
        let (provider, rest) = text.trim().split_once('(')?;
        Self::new(provider, rest.strip_suffix(')')?)
    }

    /// `getType().getTypeName()`.
    pub fn provider(&self) -> &'static str {
        match self {
            Self::BuiltIn(_) => BUILT_IN,
            Self::File(_) => FILE,
        }
    }

    /// `getPath`.
    pub fn path(&self) -> &str {
        match self {
            Self::BuiltIn(path) | Self::File(path) => path,
        }
    }

    /// `FilePath.file` — the file it names, there or not, in the folder it would be written to.
    pub fn file(&self, mounts: &AssetMounts) -> Option<PathBuf> {
        let Self::File(path) = self else {
            return None;
        };
        if path.starts_with(ASSETS_PREFIX) {
            return mounts.resolve(path);
        }
        if let Some(rest) = path.strip_prefix("./") {
            let file = normalize(&mounts.game().join(rest));
            let inside = relative(&file, mounts.game())?;
            return (!inside.as_os_str().is_empty()).then_some(file);
        }
        if let Some(rest) = path.strip_prefix("assets/") {
            let (namespace, rest) = rest.split_once('/')?;
            let folder = mounts.directory_of(namespace)?;
            return is_file_path(rest).then(|| folder.join(rest));
        }
        Some(PathBuf::from(path)).filter(|path| path.is_absolute())
    }

    /// `toResourceLocation` — the namespace and the path the game finds the file by. `None` when it is in
    /// no namespace, or has a name no location can spell.
    pub fn location(&self) -> Option<(&str, &str)> {
        let Self::File(path) = self else {
            return None;
        };
        let inside = path.strip_prefix(ASSETS_PREFIX);
        let inside = inside.or_else(|| path.strip_prefix("assets/"))?;
        let location = inside.split_once('/')?;
        is_location(location.0, location.1).then_some(location)
    }

    /// Whether it means the same file on another machine. One that does not is only read by a provider
    /// somebody made for its folder, and never because a project names it.
    pub fn is_portable(&self) -> bool {
        let path = self.path();
        path.starts_with("./") || path.starts_with("assets/")
    }
}

impl Display for ResourcePath {
    /// `getPathWithType`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}({})", self.provider(), self.path())
    }
}

impl Serialize for ResourcePath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// `V2`, `V1` and `V0` of the codec.
#[derive(Deserialize)]
#[serde(untagged)]
enum Saved {
    Text(String),
    Typed {
        r#type: String,
        path: String,
    },
    Flagged {
        #[serde(rename = "built-in")]
        is_built_in: bool,
        path: String,
    },
}

impl<'de> Deserialize<'de> for ResourcePath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let path = match Saved::deserialize(deserializer)? {
            Saved::Text(text) => Self::parse(&text),
            Saved::Typed { r#type, path } => Self::new(&r#type, &path),
            Saved::Flagged { is_built_in, path } => {
                Self::new(if is_built_in { BUILT_IN } else { FILE }, &path)
            }
        };
        path.ok_or_else(|| D::Error::custom("not a resource path"))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{from_value, json};

    use super::*;

    fn file(path: &str) -> ResourcePath {
        ResourcePath::File(path.to_owned())
    }

    /// The game in `game` of the folder the tests run in, which need not be there.
    fn mounts() -> AssetMounts {
        AssetMounts::new(Path::new("game"))
    }

    #[test]
    fn a_path_is_written_and_read() {
        for text in [
            "built-in(ui-mc:RECT)",
            "file(./ldlib2/assets/a/b (1).color.json)",
        ] {
            let path = ResourcePath::parse(&format!(" {text} ")).unwrap();
            assert_eq!(path.to_string(), text);
            assert_eq!(json!(path), json!(text));
            assert_eq!(from_value::<ResourcePath>(json!(text)).unwrap(), path);
            assert_eq!(
                ResourcePath::of_texture(&path.texture()),
                Some(path.clone())
            );
            let by_style = Texture::parse(&path.texture().to_string()).unwrap();
            assert_eq!(ResourcePath::of_texture(&by_style), Some(path));
        }
        for text in ["", "red", "built-in()", "file(a", "cloud(a)", "(a)"] {
            assert_eq!(ResourcePath::parse(text), None, "{text}");
            assert!(from_value::<ResourcePath>(json!(text)).is_err());
        }
        assert_eq!(ResourcePath::of_texture(&Texture::fill(1)), None);
    }

    #[test]
    fn what_older_versions_saved_is_read() {
        let read = |saved| from_value::<ResourcePath>(saved).unwrap();
        let red = ResourcePath::BuiltIn("built-in:red".to_owned());
        assert_eq!(read(json!({ "built-in": true, "path": "red" })), red);
        assert_eq!(read(json!({ "type": "built-in", "path": "red" })), red);
        let here = file("./ldlib2/assets/a/x.color.json");
        for path in [
            r"C:\Users\someone\run\ldlib2\assets\a\\x.color.json",
            "/home/someone/ldlib2/assets/a/x.color.json/",
            "ldlib2/assets/a/x.color.json",
        ] {
            assert_eq!(read(json!({ "built-in": false, "path": path })), here);
        }
        assert_eq!(
            read(json!("pack(demo:ui/a.json)")).path(),
            "assets/demo/ui/a.json"
        );
        assert_eq!(ResourcePath::parse("pack(demo:../a.json)"), None);
    }

    #[test]
    fn a_file_has_one_name_however_it_is_reached() {
        let mut mounts = mounts();
        mounts.mount("demo", Path::new("source"), "Demo").unwrap();
        let of = |path: &str| ResourcePath::of_file(&mounts, Path::new(path)).unwrap();
        let game = mounts.game().to_owned();
        assert_eq!(of("ldlib2/a.json"), file("./ldlib2/a.json"));
        assert_eq!(of("./ldlib2/x/../a.json"), file("./ldlib2/a.json"));
        let whole = ResourcePath::of_file(&mounts, &game.join("ldlib2").join("a.json"));
        assert_eq!(whole, Some(file("./ldlib2/a.json")));
        let mounted = ResourcePath::of_file(&mounts, &game.with_file_name("source").join("a.json"));
        let mounted = mounted.unwrap();
        assert_eq!(mounted, file("./ldlib2/assets/demo/a.json"));
        let there = game.with_file_name("source").join("a.json");
        assert_eq!(mounted.file(&mounts), Some(there));

        // One that is in neither has its whole path, and is nobody else's.
        let outside = game.with_file_name("other").join("a.json");
        let path = ResourcePath::of_file(&mounts, &outside).unwrap();
        assert_eq!(path.file(&mounts), Some(outside));
        assert!(!path.is_portable() && mounted.is_portable());
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_on_another_machine_is_found_again() {
        let mounts = mounts();
        let there = Path::new(r"\\server\share\things\a.color.json");
        let path = ResourcePath::of_file(&mounts, there).unwrap();
        assert_eq!(path, file("//server/share/things/a.color.json"));
        assert_eq!(ResourcePath::parse(&path.to_string()), Some(path.clone()));
        assert_eq!(path.file(&mounts).unwrap(), there);
        assert!(!path.is_portable());
    }

    #[test]
    fn a_reference_stays_in_the_game() {
        let mounts = mounts();
        for path in [
            "./../a.json",
            "./ldlib2/../../a.json",
            "./ldlib2/assets/demo/../../../../a.json",
            "assets/demo/../a.json",
            "assets/../a.json",
            "./",
            "a.json",
        ] {
            assert_eq!(file(path).file(&mounts), None, "{path}");
        }
        let shipped = file("assets/demo/ui/a.json");
        let own = mounts.directory_of("demo").unwrap().join("ui/a.json");
        assert_eq!(shipped.file(&mounts), Some(own));
        assert_eq!(ResourcePath::BuiltIn("a:b".to_owned()).file(&mounts), None);
    }

    #[test]
    fn a_location_is_what_the_game_can_spell() {
        let location = |path: &str| file(path).location().map(|(a, b)| format!("{a}:{b}"));
        let demo = Some("demo:ui/a.json".to_owned());
        assert_eq!(location("./ldlib2/assets/demo/ui/a.json"), demo);
        assert_eq!(location("assets/demo/ui/a.json"), demo);
        for path in [
            "./ldlib2/assets/demo",
            "./ldlib2/assets/demo/My File.json",
            "./ldlib2/assets/Demo/a.json",
            "./ldlib2/a.json",
            "/home/assets/demo/a.json",
        ] {
            assert_eq!(location(path), None, "{path}");
        }
    }
}
