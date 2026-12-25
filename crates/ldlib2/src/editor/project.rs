//! `editor.project` — `IProject`, what an editor edits, and `ProjectType`, how those of a kind are made,
//! found and saved.
//!
//! `ProjectType` is a class in Java to be extended, with a factory for the plain case. It is a trait
//! here, of which three methods have to be written. Java's project also has to say which type it is, and
//! has that type's suffix, name and icon again. Here it is always the type that is asked, and it is handed
//! the project.
//!
//! # Files
//!
//! NBT is JSON in this crate, and so is a project's file: `{"meta": {…}, "data": {…}}`, with the same
//! things in it as Java's. One that Java wrote is binary, and is not read. A file only a resource pack
//! has is found through [`AssetFiles`], as there.
//!
//! # What was dropped
//!
//! - `getResources`. Whoever opens a project knows its type, and hands the panels the
//!   [`Resources`](super::resource::Resources) for that.
//! - `openProject`, which is [`ProjectType::load`] and then the editor's `loadProject`. For the same
//!   reason a project hears of the editor's [`Keymap`] when it is opened, and of nothing else of it. That
//!   is what Java's own example wants the editor for.
//! - `setDefaultIcon`. Two mods would fight over it.
//! - `PackAssets.registerSuffix` in the constructor. [`PackAssets`] is no global, and whoever has it and
//!   the types calls its `register_suffix`.
//!
//! [`PackAssets`]: crate::utils::assets::PackAssets

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::keymap::Keymap;
use crate::gui::texture::Icons;
use crate::gui::ui::style::values::Texture;
use crate::gui::ui::util::MenuBuilder;
use crate::utils::assets::AssetFiles;
use crate::utils::data::CompoundTag;
use crate::utils::files::FileUtility;

/// `IProject`.
pub trait Project {
    /// `serializeProject`.
    fn save(&self) -> CompoundTag;

    /// `deserializeProject`.
    fn load(&mut self, saved: &CompoundTag);

    /// `getVersion`, which is in the file.
    fn version(&self) -> &str {
        "1.0"
    }

    /// `initNewProject` — fills in what a new one has, before [`Self::on_open`].
    fn init_new(&mut self) {}

    /// `onLoad` — it was opened. The place to register its actions. The keymap outlives it, so it should
    /// keep the subscription.
    fn on_open(&mut self, _keymap: &Keymap) {}

    /// `onClosed` — and to take them away.
    fn on_close(&mut self) {}
}

/// `ProjectType`.
pub trait ProjectType {
    /// `getName`, a translation key.
    fn name(&self) -> &str;

    /// `getSuffix` — how the names of its files end, dot included.
    fn suffix(&self) -> &str;

    /// `getProjectCreator`.
    fn create(&self) -> Box<dyn Project>;

    /// `getIcon`. At first `getDefaultIcon`.
    fn icon(&self) -> Texture {
        Icons::get("project").unwrap_or_default()
    }

    /// `getIcon(file)` — for a type that has a picture in each of its files. Asked for every one in a
    /// folder whenever that is shown.
    fn icon_of(&self, _file: &Path) -> Texture {
        self.icon()
    }

    /// `getRootSavePath` — where in the folder of all projects this one goes.
    fn save_folder(&self, _project: &dyn Project, projects: &Path) -> PathBuf {
        projects.to_owned()
    }

    /// `appendFileMenu` — adds to the menu one of its files has in the asset browser.
    fn append_file_menu(&self, _file: &Path, _menu: &mut MenuBuilder) {}

    /// `newEmptyProject`.
    fn new_project(&self) -> Box<dyn Project> {
        let mut project = self.create();
        project.init_new();
        project
    }

    /// `getDefaultSaveFile` — the first of `new`, `new_1`, `new_2` and so on that nothing has.
    fn default_save_file(
        &self,
        project: &dyn Project,
        projects: &Path,
        files: &AssetFiles,
    ) -> PathBuf {
        let folder = self.save_folder(project, projects);
        let mut file = folder.join(format!("new{}", self.suffix()));
        let mut index = 1;
        while files.locate(&file).is_some() {
            file = folder.join(format!("new_{index}{}", self.suffix()));
            index += 1;
        }
        file
    }

    /// `serializeNBT` — all that is in the file of a project, `getMetadata` included.
    fn to_file(&self, project: &dyn Project) -> Value {
        json!({
            "meta": {
                "version": project.version(),
                "suffix": self.suffix(),
                "name": self.name(),
            },
            "data": project.save(),
        })
    }

    /// `loadProjectFromFile`. Without a `data` in it the project is given nothing to load.
    ///
    /// # Errors
    ///
    /// When there is no such file, it cannot be read, or it is something else.
    fn load(&self, file: &Path, files: &AssetFiles) -> io::Result<Box<dyn Project>> {
        let Value::Object(mut saved) = read(file, files)? else {
            return Err(ErrorKind::InvalidData.into());
        };
        let data = match saved.remove("data") {
            Some(Value::Object(data)) => data,
            None => CompoundTag::new(),
            Some(_) => return Err(ErrorKind::InvalidData.into()),
        };
        let mut project = self.create();
        project.load(&data);
        Ok(project)
    }

    /// `saveProjectToFile`.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    fn save(&self, project: &dyn Project, file: &Path) -> io::Result<()> {
        FileUtility::save_json(file, &self.to_file(project))
    }

    /// `isProjectDirty` — whether saving it would change the file.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    fn is_dirty(&self, project: &dyn Project, file: &Path, files: &AssetFiles) -> io::Result<bool> {
        // By way of the text, which may have fewer digits than a number.
        let text = self.to_file(project).to_string();
        let project: Value = serde_json::from_str(&text)?;
        Ok(project != read(file, files)?)
    }
}

/// `AssetFiles.readNbt`.
fn read(file: &Path, files: &AssetFiles) -> io::Result<Value> {
    let found = files.locate(file).ok_or(ErrorKind::NotFound)?;
    FileUtility::load_json(&found)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::rc::Rc;

    use uuid::Uuid;

    use super::*;
    use crate::editor::keymap::EditorAction;
    use crate::syncdata::Subscription;
    use crate::utils::assets::{AssetLayer, AssetMounts, PackAssets};
    use crate::utils::scope::Scope;

    /// A project of one number, and an action while it is open.
    struct Notes {
        saved: Rc<RefCell<CompoundTag>>,
        action: Option<Subscription>,
    }

    impl Project for Notes {
        fn save(&self) -> CompoundTag {
            self.saved.borrow().clone()
        }

        fn load(&mut self, saved: &CompoundTag) {
            self.saved.replace(saved.clone());
        }

        fn on_open(&mut self, keymap: &Keymap) {
            let run = EditorAction::new("notes:run", |_| true);
            self.action = Some(keymap.register(run));
        }

        fn on_close(&mut self) {
            if let Some(mut action) = self.action.take() {
                action.unsubscribe();
            }
        }
    }

    /// The type, and what the last project it made has in it.
    #[derive(Default)]
    struct NotesType(RefCell<Rc<RefCell<CompoundTag>>>);

    impl NotesType {
        fn put(&self, value: f64) {
            let last = self.0.borrow();
            last.borrow_mut().insert("a".to_owned(), json!(value));
        }
    }

    impl ProjectType for NotesType {
        fn name(&self) -> &str {
            "editor.notes"
        }

        fn suffix(&self) -> &str {
            ".notes.json"
        }

        fn create(&self) -> Box<dyn Project> {
            self.0.replace(Rc::default());
            Box::new(Notes {
                saved: Rc::clone(&self.0.borrow()),
                action: None,
            })
        }
    }

    fn scratch() -> (PathBuf, Scope<'static>) {
        let folder = std::env::temp_dir().join(format!("ldlib2-project-{}", Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        let remove = folder.clone();
        let scope = Scope::new(move || {
            let _ = fs::remove_dir_all(remove);
        });
        (folder, scope)
    }

    fn files(folder: &Path, layers: Vec<AssetLayer>) -> AssetFiles {
        AssetFiles {
            mounts: AssetMounts::new(folder),
            packs: PackAssets::new(layers),
        }
    }

    #[test]
    fn an_empty_project_is_saved_and_opened_again() {
        let (folder, _scope) = scratch();
        let files = files(&folder, Vec::new());
        let kind = NotesType::default();
        let project = kind.new_project();
        let file = kind.default_save_file(&*project, &folder, &files);
        assert_eq!(file, folder.join("new.notes.json"));
        let missing = kind.is_dirty(&*project, &file, &files).unwrap_err();
        assert_eq!(missing.kind(), ErrorKind::NotFound);
        kind.save(&*project, &file).unwrap();
        let written: Value = FileUtility::load_json(&file).unwrap();
        let expected = json!({
            "meta": { "version": "1.0", "suffix": ".notes.json", "name": "editor.notes" },
            "data": {},
        });
        assert_eq!(written, expected);
        assert!(!kind.is_dirty(&*project, &file, &files).unwrap());
        let next = kind.default_save_file(&*project, &folder, &files);
        assert_eq!(next, folder.join("new_1.notes.json"));
        fs::write(&next, "").unwrap();
        let next = kind.default_save_file(&*project, &folder, &files);
        assert_eq!(next, folder.join("new_2.notes.json"));

        let opened = kind.load(&file, &files).unwrap();
        assert!(opened.save().is_empty());
        // A file with nothing in it at all is as empty.
        fs::write(&file, "{}").unwrap();
        assert!(kind.load(&file, &files).unwrap().save().is_empty());
        assert!(kind.is_dirty(&*opened, &file, &files).unwrap());
        // Something else must not be taken for a project without anything in it, and saved over.
        for other in [
            "not json",
            "[1, 2]",
            r#"{"data": "x"}"#,
            r#"{"data": null}"#,
        ] {
            fs::write(&file, other).unwrap();
            assert!(kind.load(&file, &files).is_err(), "{other}");
        }
        assert_ne!(kind.icon(), Texture::default());
        assert_eq!(kind.icon_of(&file), kind.icon());
    }

    #[test]
    fn a_project_is_dirty_until_it_is_saved() {
        let (folder, _scope) = scratch();
        let files = files(&folder, Vec::new());
        let kind = NotesType::default();
        let project = kind.new_project();
        let file = folder.join("sub").join("a.notes.json");
        kind.save(&*project, &file).unwrap();
        for value in [1.0, 0.1, 1.0 / 3.0, f64::MIN_POSITIVE, f64::MAX] {
            kind.put(value);
            assert!(kind.is_dirty(&*project, &file, &files).unwrap(), "{value}");
            kind.save(&*project, &file).unwrap();
            assert!(!kind.is_dirty(&*project, &file, &files).unwrap(), "{value}");
        }
    }

    #[test]
    fn a_project_that_is_packed_can_be_opened() {
        let (folder, _scope) = scratch();
        let kind = NotesType::default();
        let project = kind.new_project();
        kind.put(4.0);
        let layer = folder.join("layer");
        let packed = layer.join("mod").join("a.notes.json");
        kind.save(&*project, &packed).unwrap();
        let layers = vec![AssetLayer {
            source: "a mod".to_owned(),
            root: layer,
        }];
        let files = files(&folder, layers);
        let own = files.mounts.directory_of("mod").unwrap();
        let named = own.join("a.notes.json");
        assert!(!named.exists());
        let opened = kind.load(&named, &files).unwrap();
        assert_eq!(opened.save()["a"], json!(4.0));
    }

    #[test]
    fn a_project_brings_its_actions_and_takes_them_along() {
        let keymap = Keymap::default();
        let mut project = NotesType::default().new_project();
        project.on_open(&keymap);
        assert!(keymap.action("notes:run").is_some());
        project.on_close();
        assert!(keymap.actions().is_empty());
    }
}
