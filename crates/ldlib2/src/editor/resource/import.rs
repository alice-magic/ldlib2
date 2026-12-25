//! `ResourceFileImport`, `ResourceImportContext` and `ResourceProviderContainer.importFiles` — files from
//! outside the game that become resources.
//!
//! A resource's own file is read. Any other is only good for something once the game can find it by a
//! location, so one that is not in the assets folder yet is copied there, to where the user says.
//!
//! The context is an object in Java, handed from the panel to the kind and called back once. Which of the two
//! things happens is known from the file here, by [`ResourceKind::name_in`] and [`ResourceKind::rule_for`],
//! so nobody has to be handed one. What is left is a queue: the next file waits until the question about the
//! last was answered.
//!
//! # Deviations
//!
//! - A file in a mounted namespace is used where it is. Java copies it, for it is not in the assets folder.
//! - What went wrong with one file is read before the next is asked about. In Java that question closes it.
//!
//! [`ResourceKind::name_in`]: super::kind::ResourceKind::name_in
//! [`ResourceKind::rule_for`]: super::kind::ResourceKind::rule_for

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::Value;

use super::kind::{ImportRule, ResourceKind};
use super::path::{ResourcePath, is_location};
use crate::gui::ui::elements::Toolkit;
use crate::gui::ui::elements::dialog::Dialog;
use crate::gui::ui::elements::file_dialog::name_of;
use crate::gui::ui::widget::{UIElement, WeakUIElement};
use crate::utils::assets::AssetFiles;

/// `IMPORT_NAMESPACE`.
const NAMESPACE: &str = "ldlib2";
const TITLE: &str = "editor.resource.import_failed";
const UNREADABLE: &str = "editor.resource.import_unreadable";
const INVALID_PATH: &str = "editor.resource.import_invalid_path";

/// `sanitizeName` — a name made of what a location may have in it: `My Image (2)` is `my_image__2_`.
pub fn sanitize(name: &str) -> String {
    let is_allowed = |c: char| is_location(NAMESPACE, &format!("a{c}a")) && c != '/';
    let name = name.to_lowercase();
    let name: String = name
        .chars()
        .map(|c| if is_allowed(c) { c } else { '_' })
        .collect();
    if name.is_empty() {
        "imported".to_owned()
    } else {
        name
    }
}

/// `suggestedName` — what a resource made of that file is called.
pub fn suggested_name(file: &Path) -> String {
    let name = name_of(file);
    sanitize(name.split('.').next().unwrap_or_default())
}

/// `freeTarget` — a path in the namespace that nothing is at, so that the same file twice is two.
fn free_target(files: &AssetFiles, folder: &Path, path: &str) -> String {
    let (base, suffix) = match path.rfind('.') {
        Some(dot) => path.split_at(dot),
        None => (path, ""),
    };
    let mut free = path.to_owned();
    let mut count = 0;
    while files.locate(&folder.join(&free)).is_some() {
        count += 1;
        free = format!("{base}_{count}{suffix}");
    }
    free
}

/// Copies a file into the namespace, and says by which path the game finds it there.
fn bring_in(files: &AssetFiles, file: &Path, path: &str) -> io::Result<String> {
    let folder = files.mounts.directory_of(NAMESPACE);
    let folder = folder.ok_or(io::ErrorKind::NotFound)?;
    let target = free_target(files, &folder, path);
    let copy = folder.join(&target);
    if let Some(parent) = copy.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(file, copy)?;
    Ok(target)
}

/// What is called with the name and the value of each resource. The name may be taken.
pub type Imported = Rc<dyn Fn(&str, Value)>;

/// `importFiles` — makes a resource of each file `kind` takes, one after the other, and calls `imported`
/// with it. Questions and complaints are shown over the UI that `owner` is in. Without one a file that takes
/// a question is left out.
pub fn import_files(
    kit: &Toolkit,
    owner: &UIElement,
    kind: &Rc<ResourceKind>,
    files: &Rc<AssetFiles>,
    dropped: impl IntoIterator<Item = PathBuf>,
    imported: Imported,
) {
    let import = Import {
        kit: kit.clone(),
        owner: owner.downgrade(),
        kind: Rc::clone(kind),
        files: Rc::clone(files),
        left: RefCell::new(dropped.into_iter().collect()),
        imported,
    };
    Rc::new(import).go_on();
}

struct Import {
    kit: Toolkit,
    owner: WeakUIElement,
    kind: Rc<ResourceKind>,
    files: Rc<AssetFiles>,
    left: RefCell<VecDeque<PathBuf>>,
    imported: Imported,
}

impl Import {
    /// Goes through the files, up to the next that there is a question about.
    fn go_on(self: &Rc<Self>) {
        loop {
            let Some(file) = self.left.borrow_mut().pop_front() else {
                return;
            };
            if !self.kind.can_import(&file) {
                continue;
            }
            let name = name_of(&file);
            if let Some(own) = self.kind.name_in(&name) {
                match self.kind.load(&file) {
                    Ok(value) => (self.imported)(own, value),
                    Err(_) if self.complain(UNREADABLE) => return,
                    Err(_) => {}
                }
                continue;
            }
            let Some(rule) = self.kind.rule_for(&name) else {
                continue;
            };
            let path = ResourcePath::of_file(&self.files.mounts, &file);
            if let Some((namespace, path)) = path.as_ref().and_then(ResourcePath::location) {
                let value = (rule.make)(namespace, path);
                (self.imported)(&suggested_name(&file), value);
                continue;
            }
            if self.ask(&file, rule) {
                return;
            }
        }
    }

    /// `resolveOrImport` — asks where the file should go. False when there is nobody to ask.
    fn ask(self: &Rc<Self>, file: &Path, rule: &ImportRule) -> bool {
        let name = name_of(file);
        let suffix = name.find('.').map_or("", |dot| &name[dot..]);
        let suffix = suffix.to_lowercase();
        let suggestion = format!("{}/{}{suffix}", rule.folder, suggested_name(file));
        let answer: Rc<RefCell<Option<String>>> = Rc::default();
        let given = Rc::clone(&answer);
        let dialog = Dialog::text(
            &self.kit,
            "editor.resource.import_destination",
            &suggestion,
            |path| is_location(NAMESPACE, path),
            move |path| {
                given.replace(Some(path.to_owned()));
            },
        );
        let (own, file, rule) = (Rc::clone(self), file.to_owned(), rule.clone());
        if let Some(dialog) = dialog.widget::<Dialog>() {
            // However it is closed, the next one is due.
            dialog.on_close(move || {
                let path = answer.take();
                let done = path.map_or(Ok(()), |path| own.finish(&file, &path, &rule));
                if done.is_ok() || done.is_err_and(|error| !own.complain(error)) {
                    own.go_on();
                }
            });
        }
        self.show(&dialog)
    }

    /// Copies the file to where the user said. What it returns is what went wrong.
    fn finish(&self, file: &Path, path: &str, rule: &ImportRule) -> Result<(), &'static str> {
        if !is_location(NAMESPACE, path) {
            return Err(INVALID_PATH);
        }
        let path = bring_in(&self.files, file, path).map_err(|_| TITLE)?;
        let value = (rule.make)(NAMESPACE, &path);
        (self.imported)(&suggested_name(file), value);
        Ok(())
    }

    /// Says what went wrong, and goes on once that was read: the next question would close it. False when
    /// there is nobody to tell.
    fn complain(self: &Rc<Self>, info: &str) -> bool {
        let notice = Dialog::notice(&self.kit, TITLE, info);
        let own = Rc::clone(self);
        if let Some(notice) = notice.widget::<Dialog>() {
            notice.on_close(move || own.go_on());
        }
        self.show(&notice)
    }

    fn show(&self, dialog: &UIElement) -> bool {
        let ui = self.owner.upgrade().and_then(|owner| owner.ui());
        let dialog = dialog.widget::<Dialog>();
        ui.zip(dialog)
            .is_some_and(|(ui, dialog)| dialog.show(ui.root()))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::fixture::{Folders, answer, dialogs};
    use super::*;
    use crate::gui::ui::elements::fixture::Bench;

    #[test]
    fn a_name_is_one_a_location_can_have() {
        assert_eq!(sanitize("My Image (2)"), "my_image__2_");
        assert_eq!(sanitize("a/b:c\\d"), "a_b_c_d");
        assert_eq!(sanitize(""), "imported");
        assert_eq!(sanitize("a-b_c"), "a-b_c");
        assert_eq!(suggested_name(Path::new("x/Red.color.json")), "red");
    }

    struct Fixture {
        folders: Folders,
        bench: Bench,
        got: Rc<RefCell<Vec<(String, Value)>>>,
    }

    impl Fixture {
        fn new(test: &str) -> Self {
            Self {
                folders: Folders::new(test),
                bench: Bench::new(),
                got: Rc::default(),
            }
        }

        fn import(&self, owner: &UIElement, files: &[&str]) {
            let got = Rc::clone(&self.got);
            let files: Vec<_> = files.iter().map(|file| self.folders.path(file)).collect();
            import_files(
                &self.bench.tools,
                owner,
                &Rc::new(ResourceKind::textures()),
                &self.folders.files_in("game"),
                files,
                Rc::new(move |name, value| got.borrow_mut().push((name.to_owned(), value))),
            );
        }
    }

    #[test]
    fn files_are_taken_one_after_the_other() {
        let fixture = Fixture::new("import");
        let folders = &fixture.folders;
        folders.resource("mine.texture.json", "texture", json!("#ff00ff00"));
        folders.resource("other.texture.json", "color", json!(1));
        folders.write("My Image.PNG", "picture");
        folders.write("note.txt", "");
        folders.write("game/ldlib2/assets/demo/textures/a.png", "picture");
        let root = fixture
            .bench
            .kit
            .element("root", "width: 100%; height: 100%");
        let ui = fixture.bench.kit.run(&root, 400, 400, "");
        fixture.import(
            &root,
            &[
                "note.txt",
                "mine.texture.json",
                "game/ldlib2/assets/demo/textures/a.png",
                "My Image.PNG",
                "nowhere.png",
                "My Image.PNG",
                "mine.texture.json",
            ],
        );
        let green = ("mine".to_owned(), json!("#ff00ff00"));
        let shipped = ("a".to_owned(), json!("sprite(demo:textures/a.png)"));
        assert_eq!(fixture.got.take(), [green.clone(), shipped]);
        // The rest waits for an answer.
        answer(&ui, None);
        let copied = folders.path("game/ldlib2/assets/ldlib2/textures/my_image.png");
        assert!(copied.is_file());
        let image = |path: &str| {
            (
                "my_image".to_owned(),
                json!(format!("sprite(ldlib2:{path})")),
            )
        };
        assert_eq!(fixture.got.take(), [image("textures/my_image.png")]);
        answer(&ui, None);
        assert_eq!(
            fixture.got.take(),
            [image("textures/my_image_1.png"), green]
        );
        assert!(dialogs(&ui).is_empty());

        // One that cannot be read is said to be, and one that is called off is not there.
        fixture.import(&root, &["other.texture.json", "My Image.PNG"]);
        assert!(
            dialogs(&ui)[0].select("text-field").is_empty(),
            "that comes first"
        );
        answer(&ui, None);
        answer(&ui, Some("no such/../place"));
        assert_eq!(
            fixture.got.take(),
            [image("textures/my_image_2.png")],
            "the last that was right"
        );
        assert!(dialogs(&ui).is_empty());
    }

    #[test]
    fn without_anybody_to_ask_only_the_others_are_taken() {
        let fixture = Fixture::new("import-nobody");
        fixture.folders.write("a.png", "picture");
        fixture
            .folders
            .resource("b.texture.json", "texture", json!("empty"));
        let nowhere = fixture.bench.tools.element(crate::gui::ui::widget::Plain);
        fixture.import(&nowhere, &["a.png", "b.texture.json"]);
        assert_eq!(fixture.got.take(), [("b".to_owned(), json!("empty"))]);
    }
}
