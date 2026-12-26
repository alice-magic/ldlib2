//! `EditorLayoutStore`, `EditorProjectStore` and `ResourceTabLayoutStore` — what an editor remembers from one
//! time to the next.
//!
//! Three classes of statics in Java, each finding the game's folder by itself and each reading and writing a
//! file of its own there. Here one [`EditorStore`] has that folder, and the three are what is in the files.
//!
//! | File in `ldlib2/editor_layouts` | |
//! |---|---|
//! | `layout.<project type>.json` | [`SavedLayout`] — last closed wins |
//! | `projects.json` | which projects were open last, and which folder the browser showed for each |
//! | `resource_views.json` | [`TabLayout`] by editor |
//!
//! NBT is JSON in this crate. What Java wrote is not read, so neither are the bare paths its first version
//! had for projects without a type.
//!
//! # Deviations
//!
//! - A file that cannot be read is an error, and not one with nothing in it. It is not written over either:
//!   the next change puts it beside the new one as `….broken`, as
//!   [`EditorSettings`](crate::editor::settings::EditorSettings) does.
//! - Something in it that makes no sense costs only itself, in all three.

use std::collections::BTreeMap;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::mem;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, from_value};

use super::dock::LayoutNode;
use super::floating::{FloatingLayout, Placement};
use super::resource_view::TabLayout;
use crate::editor::project::ProjectType;
use crate::utils::assets::AssetFiles;
use crate::utils::files::FileUtility;

const PROJECTS: &str = "projects";
const RESOURCE_VIEWS: &str = "resource_views";

/// A field that is there and makes sense, or else what a new one has.
pub(super) fn or_default<'de, D, T>(from: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + DeserializeOwned,
{
    Ok(from_value(Value::deserialize(from)?).unwrap_or_default())
}

/// Those of a list that can be read.
fn lenient<'de, D, T, C>(from: D) -> Result<C, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
    C: Default + Extend<T>,
{
    let mut read = C::default();
    if let Value::Array(all) = Value::deserialize(from)? {
        read.extend(all.into_iter().filter_map(|one| from_value(one).ok()));
    }
    Ok(read)
}

/// Those of a map.
fn lenient_map<'de, D, T>(from: D) -> Result<BTreeMap<String, T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let Value::Object(all) = Value::deserialize(from)? else {
        return Ok(BTreeMap::new());
    };
    let all = all.into_iter();
    Ok(all
        .filter_map(|(name, one)| Some((name, from_value(one).ok()?)))
        .collect())
}

/// What `EditorLayoutStore` keeps for a type of project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedLayout {
    /// The layout of the editor itself. `None` in a file with only the rest.
    pub layout: Option<LayoutNode>,
    /// `floating` — the windows that were open.
    #[serde(deserialize_with = "lenient")]
    pub floating: Vec<FloatingLayout>,
    /// `floatingBounds` and `floatingScales` — where the window of each view was last, by its name. Also of
    /// those that are docked, for when they float again.
    #[serde(deserialize_with = "lenient_map")]
    pub placements: BTreeMap<String, Placement>,
}

/// `EditorProjectStore.RecentEntry`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct RecentProject {
    /// From the game's folder on, so that it can be moved.
    path: String,
    /// `ProjectType.getName`.
    #[serde(rename = "type")]
    kind: String,
}

/// `projects.nbt`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Projects {
    /// The latest first, of every type. An editor lists and forgets only those of its own.
    #[serde(deserialize_with = "lenient")]
    recent: Vec<RecentProject>,
    #[serde(deserialize_with = "lenient_map")]
    browser_paths: BTreeMap<String, String>,
}

impl Projects {
    /// `addRecentProject` — brings one to the front, and keeps so many of its type.
    fn add(&mut self, path: String, kind: &str, limit: usize) {
        let old = mem::take(&mut self.recent);
        let new = RecentProject {
            path: path.clone(),
            kind: kind.to_owned(),
        };
        let mut own = 0;
        let is_kept = |project: &RecentProject| {
            if project.kind != kind {
                return true;
            }
            own += 1;
            own <= limit
        };
        let rest = old.into_iter();
        let rest = rest.filter(|other| other.kind != kind || other.path != path);
        self.recent = [new].into_iter().chain(rest).filter(is_kept).collect();
    }
}

/// `ResourceTabLayoutStore`.
#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
struct Strips(#[serde(deserialize_with = "lenient_map")] BTreeMap<String, TabLayout>);

/// Where all of it is.
#[derive(Clone)]
pub struct EditorStore {
    game: PathBuf,
    files: Rc<AssetFiles>,
}

impl EditorStore {
    /// For a game in that folder, whose files are these.
    pub fn new(game: impl Into<PathBuf>, files: &Rc<AssetFiles>) -> Self {
        Self {
            game: game.into(),
            files: Rc::clone(files),
        }
    }

    /// The files of the game.
    pub fn files(&self) -> &Rc<AssetFiles> {
        &self.files
    }

    /// `LDLib2.getAssetsDir()` — where projects are.
    pub fn projects_folder(&self) -> PathBuf {
        self.game.join("ldlib2").join("assets")
    }

    /// `EditorSettings.settingsFile`.
    pub fn settings_file(&self) -> PathBuf {
        self.game.join("config").join("ldlib2").join("editor.json")
    }

    /// `getFile`.
    fn file(&self, name: &str) -> PathBuf {
        // `sanitize`. The two that are no project types have no name a type could have.
        let is_plain = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
        let name = name.replace(|c| !is_plain(c), "_");
        let folder = self.game.join("ldlib2").join("editor_layouts");
        folder.join(format!("{name}.json"))
    }

    /// What is in a file, or in one that is not there.
    fn read<T: Default + DeserializeOwned>(file: &Path) -> io::Result<T> {
        match FileUtility::load_json(file) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(T::default()),
            read => read,
        }
    }

    fn edit<T: Default + Serialize + DeserializeOwned>(
        file: &Path,
        change: impl FnOnce(&mut T),
    ) -> io::Result<()> {
        let mut all = match Self::read(file) {
            Ok(all) => all,
            Err(_) => {
                let mut aside = file.as_os_str().to_owned();
                aside.push(".broken");
                FileUtility::rename(file, Path::new(aside.as_os_str()))?;
                T::default()
            }
        };
        change(&mut all);
        FileUtility::save_json(file, &all)
    }

    // ---- layouts ----

    /// `load`, `loadFloating`, `loadFloatingBounds` and `loadFloatingScales`. Nothing for a type that has no
    /// file yet.
    ///
    /// # Errors
    ///
    /// When there is a file that cannot be read.
    pub fn layout(&self, kind: &str) -> io::Result<SavedLayout> {
        Self::read(&self.file(&format!("layout.{kind}")))
    }

    /// `save`.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn save_layout(&self, kind: &str, layout: &SavedLayout) -> io::Result<()> {
        FileUtility::save_json(&self.file(&format!("layout.{kind}")), layout)
    }

    // ---- projects ----

    /// `FilePath.toGameRelative` — a path that holds wherever the game is.
    fn portable(&self, file: &Path) -> String {
        if let Some(path) = self.files.mounts.to_asset_path(file) {
            return path;
        }
        match file.strip_prefix(&self.game) {
            Ok(inside) => {
                let names: Vec<_> = inside.iter().map(|name| name.to_string_lossy()).collect();
                format!("./{}", names.join("/"))
            }
            Err(_) => file.to_string_lossy().into_owned(),
        }
    }

    /// `FilePath.resolveFile`.
    fn resolve(&self, path: &str) -> PathBuf {
        match path.strip_prefix("./") {
            Some(inside) => {
                let mounted = self.files.mounts.resolve(path);
                mounted.unwrap_or_else(|| self.game.join(inside))
            }
            None => path.into(),
        }
    }

    fn is_file(&self, path: &str) -> bool {
        let found = self.files.locate(&self.resolve(path));
        found.is_some_and(|found| FileUtility::is_file(&found))
    }

    /// `getRecentProjects` — the files of these types that were open last, the latest first, without those
    /// that are gone.
    ///
    /// # Errors
    ///
    /// When there is a file that cannot be read.
    pub fn recent_projects(&self, kinds: &[Rc<dyn ProjectType>]) -> io::Result<Vec<PathBuf>> {
        let projects: Projects = Self::read(&self.file(PROJECTS))?;
        let mut recent = projects.recent;
        recent.retain(|project| kinds.iter().any(|kind| kind.name() == project.kind));
        recent.retain(|project| self.is_file(&project.path));
        let files = recent.iter().map(|project| self.resolve(&project.path));
        Ok(files.collect())
    }

    /// `addRecentProject` — with a `limit` of none it forgets those of its type.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn add_recent_project(&self, file: &Path, kind: &str, limit: usize) -> io::Result<()> {
        let path = self.portable(file);
        Self::edit(&self.file(PROJECTS), |projects: &mut Projects| {
            // One that is gone would keep a place from one that is not. Another editor's are its own to look
            // after.
            let recent = &mut projects.recent;
            recent.retain(|project| project.kind != kind || self.is_file(&project.path));
            projects.add(path, kind, limit);
        })
    }

    /// `clearRecentProjects`.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn clear_recent_projects(&self, kinds: &[Rc<dyn ProjectType>]) -> io::Result<()> {
        Self::edit(&self.file(PROJECTS), |projects: &mut Projects| {
            let is_one = |project: &RecentProject| kinds.iter().any(|k| k.name() == project.kind);
            projects.recent.retain(|project| !is_one(project));
        })
    }

    /// `getBrowserPath` — the folder the asset browser showed when that project was open last, if it is still
    /// there.
    ///
    /// # Errors
    ///
    /// When there is a file that cannot be read.
    pub fn browser_folder(&self, project: &Path) -> io::Result<Option<PathBuf>> {
        let projects: Projects = Self::read(&self.file(PROJECTS))?;
        let folder = projects.browser_paths.get(&self.portable(project));
        let folder = folder.map(|folder| self.resolve(folder));
        Ok(folder.filter(|folder| FileUtility::is_dir(folder)))
    }

    /// `setBrowserPath`.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn set_browser_folder(&self, project: &Path, folder: &Path) -> io::Result<()> {
        let (project, folder) = (self.portable(project), self.portable(folder));
        Self::edit(&self.file(PROJECTS), |projects: &mut Projects| {
            projects.browser_paths.insert(project, folder);
        })
    }

    // ---- resource tabs ----

    /// `ResourceTabLayoutStore.load`, for an editor of that name.
    ///
    /// # Errors
    ///
    /// When there is a file that cannot be read.
    pub fn tab_layout(&self, editor: &str) -> io::Result<TabLayout> {
        let mut strips: Strips = Self::read(&self.file(RESOURCE_VIEWS))?;
        Ok(strips.0.remove(editor).unwrap_or_default())
    }

    /// `ResourceTabLayoutStore.save`.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn save_tab_layout(&self, editor: &str, layout: &TabLayout) -> io::Result<()> {
        Self::edit(&self.file(RESOURCE_VIEWS), |strips: &mut Strips| {
            strips.0.insert(editor.to_owned(), layout.clone());
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;
    use std::fs;
    use uuid::Uuid;

    use super::*;
    use crate::editor::project::Project;
    use crate::utils::assets::{AssetMounts, PackAssets};
    use crate::utils::data::CompoundTag;
    use crate::utils::scope::Scope;

    /// A type without anything in its projects.
    pub struct Kind(pub &'static str, pub &'static str);

    struct Empty;

    impl Project for Empty {
        fn save(&self) -> CompoundTag {
            CompoundTag::new()
        }

        fn load(&mut self, _: &CompoundTag) {}
    }

    impl ProjectType for Kind {
        fn name(&self) -> &str {
            self.0
        }

        fn suffix(&self) -> &str {
            self.1
        }

        fn create(&self) -> Box<dyn Project> {
            Box::new(Empty)
        }
    }

    /// A game in a folder of its own.
    pub fn scratch() -> (EditorStore, PathBuf, Scope<'static>) {
        let game = std::env::temp_dir().join(format!("ldlib2-editor-{}", Uuid::new_v4()));
        fs::create_dir_all(&game).unwrap();
        let remove = game.clone();
        let scope = Scope::new(move || {
            let _ = fs::remove_dir_all(remove);
        });
        let files = Rc::new(AssetFiles {
            mounts: AssetMounts::new(&game),
            packs: PackAssets::new([]),
        });
        (EditorStore::new(&game, &files), game, scope)
    }

    fn kinds(names: &[&'static str]) -> Vec<Rc<dyn ProjectType>> {
        let kind = |name: &&'static str| Rc::new(Kind(name, ".x")) as Rc<dyn ProjectType>;
        names.iter().map(kind).collect()
    }

    /// `path:kind` of each.
    fn list(projects: &Projects) -> Vec<String> {
        let line = |project: &RecentProject| format!("{}:{}", project.path, project.kind);
        projects.recent.iter().map(line).collect()
    }

    #[test]
    fn a_recent_project_comes_first_and_costs_no_other_type() {
        let mut projects = Projects::default();
        for (path, kind) in [("b", "graph"), ("a", "graph"), ("old", "ui")] {
            projects.add(path.to_owned(), kind, 5);
        }
        assert_eq!(list(&projects), ["old:ui", "a:graph", "b:graph"]);
        projects.add("new".to_owned(), "ui", 1);
        assert_eq!(list(&projects), ["new:ui", "a:graph", "b:graph"]);
        projects.add("b".to_owned(), "graph", 5);
        assert_eq!(list(&projects), ["b:graph", "new:ui", "a:graph"]);
        // A file of the same name in another type is another project.
        projects.add("new".to_owned(), "graph", 5);
        assert_eq!(
            list(&projects),
            ["new:graph", "b:graph", "new:ui", "a:graph"]
        );
        projects.add("c".to_owned(), "graph", 0);
        assert_eq!(list(&projects), ["new:ui"]);
    }

    #[test]
    fn projects_are_found_again_after_the_game_moved() {
        let (store, game, _scope) = scratch();
        let ui = kinds(&["ui"]);
        assert!(store.recent_projects(&ui).unwrap().is_empty());
        let folder = store.projects_folder().join("mod");
        fs::create_dir_all(&folder).unwrap();
        let outside = game.with_extension("elsewhere");
        fs::write(&outside, "").unwrap();
        let file = |name: &str| {
            let file = folder.join(name);
            fs::write(&file, "").unwrap();
            file
        };
        let (a, b, graph) = (file("a.ui"), file("b.ui"), file("a.graph"));
        for (file, kind) in [(&a, "ui"), (&graph, "graph"), (&outside, "ui"), (&b, "ui")] {
            store.add_recent_project(file, kind, 3).unwrap();
        }
        assert_eq!(
            store.recent_projects(&ui).unwrap(),
            [b.clone(), outside.clone(), a.clone()]
        );
        assert!(store.recent_projects(&[]).unwrap().is_empty());
        let both = kinds(&["graph", "ui"]);
        assert_eq!(store.recent_projects(&both).unwrap().len(), 4);
        fs::remove_file(&outside).unwrap();
        assert_eq!(store.recent_projects(&ui).unwrap(), [b.clone(), a.clone()]);
        // It does not keep its place from one that is there.
        store.add_recent_project(&file("c.ui"), "ui", 3).unwrap();
        assert_eq!(store.recent_projects(&ui).unwrap().len(), 3);

        store.set_browser_folder(&a, &folder).unwrap();
        assert_eq!(store.browser_folder(&a).unwrap(), Some(folder.clone()));
        assert_eq!(store.browser_folder(&b).unwrap(), None);

        let moved = game.with_extension("moved");
        fs::rename(&game, &moved).unwrap();
        let files = Rc::new(AssetFiles {
            mounts: AssetMounts::new(&moved),
            packs: PackAssets::new([]),
        });
        let store = EditorStore::new(&moved, &files);
        let a = store.projects_folder().join("mod").join("a.ui");
        assert!(store.recent_projects(&ui).unwrap().contains(&a));
        assert!(store.browser_folder(&a).unwrap().is_some());
        store.clear_recent_projects(&ui).unwrap();
        assert_eq!(store.recent_projects(&both).unwrap().len(), 1);
        fs::remove_dir_all(moved).unwrap();
    }

    #[test]
    fn a_layout_is_kept_for_each_type_of_project() {
        let (store, game, _scope) = scratch();
        assert_eq!(store.layout("a:b").unwrap(), SavedLayout::default());
        let layout = SavedLayout {
            layout: Some(LayoutNode::editor()),
            floating: vec![FloatingLayout {
                placement: Placement::default(),
                layout: LayoutNode::pane("x"),
            }],
            placements: [("history".to_owned(), Placement::default())].into(),
        };
        store.save_layout("a:b", &layout).unwrap();
        assert_eq!(store.layout("a:b").unwrap(), layout);
        assert_eq!(store.layout("other").unwrap(), SavedLayout::default());
        // A type may be called anything, and is still a file in that folder, and no other's.
        for name in ["../../up", "projects", "resource_views"] {
            store.save_layout(name, &layout).unwrap();
        }
        assert_eq!(FileUtility::list_directory(&game).len(), 1);
        assert!(store.recent_projects(&kinds(&["ui"])).unwrap().is_empty());

        // One window that makes no sense does not cost the rest.
        let file = store.file("layout.a:b");
        let mut saved: Value = FileUtility::load_json(&file).unwrap();
        let floating = saved["floating"].as_array_mut().unwrap();
        floating.insert(0, json!({ "x": "far" }));
        floating.push(json!(5));
        saved["placements"]["broken"] = json!("here");
        FileUtility::save_json(&file, &saved).unwrap();
        assert_eq!(store.layout("a:b").unwrap(), layout);
    }

    #[test]
    fn a_file_that_is_broken_is_an_error_and_kept() {
        let (store, _, _scope) = scratch();
        let ui = kinds(&["ui"]);
        for name in [PROJECTS, RESOURCE_VIEWS, "layout.a"] {
            FileUtility::save_json(&store.file(name), &0).unwrap();
            fs::write(store.file(name), "{ \"mine\": 1, }").unwrap();
        }
        assert!(store.recent_projects(&ui).is_err() && store.layout("a").is_err());
        assert!(store.browser_folder(Path::new("a")).is_err() && store.tab_layout("a").is_err());

        store.clear_recent_projects(&ui).unwrap();
        store.save_tab_layout("a", &TabLayout::default()).unwrap();
        assert!(store.recent_projects(&ui).unwrap().is_empty());
        assert_eq!(store.tab_layout("a").unwrap(), TabLayout::default());
        for name in [PROJECTS, RESOURCE_VIEWS] {
            let mut aside = store.file(name).into_os_string();
            aside.push(".broken");
            assert_eq!(fs::read_to_string(aside).unwrap(), "{ \"mine\": 1, }");
        }
    }

    #[test]
    fn one_editor_keeps_the_strip_of_another() {
        let (store, _, _scope) = scratch();
        let mut layout = TabLayout::default();
        layout.hidden.insert("color".to_owned());
        store.save_tab_layout("graph", &layout).unwrap();
        store.save_tab_layout("ui", &TabLayout::default()).unwrap();
        assert_eq!(store.tab_layout("graph").unwrap(), layout);
        assert_eq!(store.tab_layout("ui").unwrap(), TabLayout::default());
    }
}
