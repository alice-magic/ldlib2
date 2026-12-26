//! `editor.settings` — what the user of an editor has set.
//!
//! [`Settings`] is a page of them, and [`EditorSettings`] has the pages of one editor and the file they
//! are in. The pages Java registers are in [`pages`].
//!
//! # Without an editor
//!
//! Java hands every page the `Editor` when it is loaded and again when it is applied, for reading the
//! file makes new ones. Here a page is given what it needs when it is made and reads a file into itself,
//! so it is one thing for as long as the editor is there. Then nobody has to look one up, either:
//! `BehaviorSettings.of(editor)` is the one that was registered.
//!
//! A `Codec` is [`Settings::save`] and [`Settings::load`], and `getDisplayName` is
//! [`Settings::display_name`].
//!
//! # Deviations
//!
//! - What is in the file for a page that is not registered stays there. Java writes only its own, and an
//!   editor without some page takes that page from all the others.
//! - What was applied is remembered as it is afterwards. A scale there is no room for is a smaller one
//!   then, and in Java the settings are never clean again.
//! - `markDirty` is gone. [`EditorSettings::is_dirty`] looks, as Java's does, and what it looks at is
//!   everything there is to be dirty.

pub mod pages;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::io;

use serde_json::Value;

use super::language_key;
use crate::configurator::core::{ConfiguratorGroup, IConfigurable};
use crate::configurator::ui;
use crate::gui::ui::elements::Toolkit;
use crate::gui::ui::elements::container::SplitView;
use crate::gui::ui::elements::inspector::Inspector;
use crate::gui::ui::elements::keywords::Axis;
use crate::gui::ui::elements::scroll::ScrollerView;
use crate::gui::ui::elements::tree_list::TreeList;
use crate::gui::ui::style::values::Length;
use crate::gui::ui::util::{ITreeNode, TreeBuilder, TreeNode};
use crate::gui::ui::widget::UIElement;
use crate::utils::data::CompoundTag;
use crate::utils::files::FileUtility;

const FULL: Length = Length::Percent(100.0);
/// How much of the panel the list of pages has.
const TREE_SHARE: f32 = 30.0;

/// `Settings` — a page. What it has to set is its [`IConfigurable`].
pub trait Settings: IConfigurable {
    /// `getId`.
    fn id(&self) -> &str;

    /// `getPath` — where in the tree of pages it is, `Parent.Child`. Several can be in one place.
    fn path(&self) -> &str;

    /// `codec.encodeStart`.
    fn save(&self) -> Value;

    /// `codec.parse`. False when it makes no sense, and then nothing has changed.
    fn load(&self, saved: &Value) -> bool;

    /// `onApply` — has the editor go by it.
    fn apply(&self);

    /// `getDisplayName`, a translation key.
    fn display_name(&self) -> String {
        language_key("settings", self.id())
    }
}

/// The pages at one place, or none where there is only a place below.
type Pages = Vec<Rc<dyn Settings>>;

/// `EditorSettings` — the pages of an editor, in the order they came.
pub struct EditorSettings {
    /// `settingsFile`. In Java `config/ldlib2/editor.json` of the game.
    pub file: PathBuf,
    settings: RefCell<Pages>,
    /// `storedSettings` — what was last applied.
    applied: RefCell<CompoundTag>,
}

impl EditorSettings {
    /// `new EditorSettings(editor)`, without any pages.
    pub fn new(file: impl Into<PathBuf>) -> Self {
        Self {
            file: file.into(),
            settings: RefCell::default(),
            applied: RefCell::default(),
        }
    }

    /// `registerSettings` — in place of the page with that id.
    pub fn register(&self, settings: Rc<dyn Settings>) {
        let mut all = self.settings.borrow_mut();
        match all.iter_mut().find(|known| known.id() == settings.id()) {
            Some(known) => *known = settings,
            None => all.push(settings),
        }
    }

    /// `unregisterSettings`.
    pub fn unregister(&self, id: &str) {
        self.settings
            .borrow_mut()
            .retain(|settings| settings.id() != id);
    }

    /// `getSettings`.
    pub fn get(&self, id: &str) -> Option<Rc<dyn Settings>> {
        self.all().into_iter().find(|settings| settings.id() == id)
    }

    /// A copy, for a page may do anything.
    fn all(&self) -> Pages {
        self.settings.borrow().clone()
    }

    /// `serializeSettings` — every page by its id.
    pub fn save(&self) -> CompoundTag {
        let all = self.all().into_iter();
        all.map(|settings| (settings.id().to_owned(), settings.save()))
            .collect()
    }

    /// `deserializeSettings` — the ids of the pages whose part made no sense, which are as they were.
    pub fn load(&self, saved: &CompoundTag) -> Vec<String> {
        let mut refused = Vec::new();
        for settings in self.all() {
            let saved = saved.get(settings.id());
            if saved.is_some_and(|saved| !settings.load(saved)) {
                refused.push(settings.id().to_owned());
            }
        }
        refused
    }

    /// `saveAllSettingsToFile`. A file that cannot be read, say because of a comma too many, is kept
    /// beside the new one as `….broken`: other editors have pages in it.
    ///
    /// # Errors
    ///
    /// When the file cannot be written, or a broken one not be put aside.
    pub fn save_to_file(&self) -> io::Result<()> {
        let mut all = CompoundTag::new();
        if FileUtility::exists(&self.file) {
            match FileUtility::load_json(&self.file) {
                Ok(saved) => all = saved,
                Err(_) => {
                    let mut aside = self.file.clone().into_os_string();
                    aside.push(".broken");
                    FileUtility::rename(&self.file, Path::new(aside.as_os_str()))?;
                }
            }
        }
        all.extend(self.save());
        FileUtility::save_json(&self.file, &all)
    }

    /// `loadAllSettingsFromFile`, with what [`Self::load`] gives. Without a file nothing happens.
    ///
    /// # Errors
    ///
    /// When there is a file that cannot be read.
    pub fn load_from_file(&self) -> io::Result<Vec<String>> {
        if self.settings.borrow().is_empty() || !FileUtility::exists(&self.file) {
            return Ok(Vec::new());
        }
        Ok(self.load(&FileUtility::load_json(&self.file)?))
    }

    /// `applyCurrentSettings` — applies the pages that are not as they were the last time.
    pub fn apply(&self) {
        let (now, before) = (self.save(), self.applied.borrow().clone());
        for settings in self.all() {
            if now.get(settings.id()) != before.get(settings.id()) {
                settings.apply();
            }
        }
        // Not as it was before: a page may have settled for less.
        self.applied.replace(self.save());
    }

    /// `restoreSettings` — back to what was last applied.
    pub fn restore(&self) {
        let applied = self.applied.borrow().clone();
        self.load(&applied);
    }

    /// `isDirty` — whether something was set and not applied.
    pub fn is_dirty(&self) -> bool {
        *self.applied.borrow() != self.save()
    }

    /// `createSettingsTree` — the pages by their paths.
    pub fn tree(&self) -> TreeNode<String, Pages> {
        let mut tree = TreeBuilder::<_, Pages>::new("editor.settings".to_owned());
        for settings in self.all() {
            let path: Vec<_> = settings.path().split('.').map(str::to_owned).collect();
            tree.dive_branch(path, |branch| {
                let mut pages = branch.current().content().unwrap_or_default();
                pages.push(settings);
                branch.content(pages);
            });
        }
        tree.build()
    }

    /// `createSettingsPanel` — the tree on the left, and on the right the page that is selected.
    pub fn panel(&self, kit: &Toolkit) -> UIElement {
        let inspector = kit.element(Inspector::new(kit));
        let layout = inspector.layout();
        layout.width(FULL).height(FULL).margin_left(2.0);
        if let Some(inspector) = inspector.widget::<Inspector>() {
            inspector.set_editor(ui::maker());
        }

        let tools = kit.clone();
        let list = TreeList::new(kit, move |node: &TreeNode<String, Pages>| {
            tools.tree_text_row(node.key().as_str())
        });
        let list = kit.element(list);
        list.layout().width(FULL).height(FULL);
        if let Some(tree) = list.widget::<TreeList<TreeNode<String, Pages>>>() {
            let shown = inspector.downgrade();
            tree.set_root(Some(self.tree())).on_select(move |selected| {
                let shown = shown.upgrade();
                let Some(inspector) = shown.as_ref().and_then(UIElement::widget::<Inspector>)
                else {
                    return;
                };
                let pages = match selected {
                    [node] => node.content(),
                    _ => None,
                };
                match pages {
                    Some(pages) => {
                        inspector.inspect(Rc::new(move |father: &mut ConfiguratorGroup| {
                            pages
                                .iter()
                                .for_each(|page| page.build_configurator(father));
                        }))
                    }
                    None => {
                        inspector.clear();
                        inspector
                    }
                };
            });
        }
        let scroller = kit.element(ScrollerView::new(kit));
        scroller.layout().width(FULL).height(FULL);
        if let Some(view) = scroller.widget::<ScrollerView>() {
            view.container.add_child(&list);
        }

        let panel = kit.element(SplitView::new(kit, Axis::Horizontal));
        panel.layout().flex(Some(1.0)).width(FULL);
        if let Some(split) = panel.widget::<SplitView>() {
            split.set_first(&scroller).set_second(&inspector);
            split.set_percentage(TREE_SHARE);
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use serde_json::json;
    use uuid::Uuid;

    use super::pages::{BehaviorSettings, KeymapSettings};
    use super::*;
    use crate::configurator::ui::fixture::{parts, type_into};
    use crate::editor::keymap::{EditorAction, Keymap, page::KeymapPage};
    use crate::gui::ui::elements::fixture::{Bench, of};
    use crate::gui::ui::elements::text_field::TextField;
    use crate::utils::scope::Scope;

    /// A page with one number, that counts how often it is applied.
    struct Page {
        id: &'static str,
        path: &'static str,
        number: Cell<i64>,
        applied: Cell<usize>,
    }

    impl Page {
        fn new(id: &'static str, path: &'static str) -> Rc<Self> {
            Rc::new(Self {
                id,
                path,
                number: Cell::new(1),
                applied: Cell::new(0),
            })
        }
    }

    impl IConfigurable for Page {
        fn build_configurator(&self, _: &mut ConfiguratorGroup) {}
    }

    impl Settings for Page {
        fn id(&self) -> &str {
            self.id
        }

        fn path(&self) -> &str {
            self.path
        }

        fn save(&self) -> Value {
            json!(self.number.get())
        }

        fn load(&self, saved: &Value) -> bool {
            saved.as_i64().map(|saved| self.number.set(saved)).is_some()
        }

        fn apply(&self) {
            self.applied.set(self.applied.get() + 1);
        }
    }

    fn scratch() -> (PathBuf, Scope<'static>) {
        let folder = std::env::temp_dir().join(format!("ldlib2-settings-{}", Uuid::new_v4()));
        let remove = folder.clone();
        let scope = Scope::new(move || {
            let _ = std::fs::remove_dir_all(remove);
        });
        (folder.join("config").join("editor.json"), scope)
    }

    #[test]
    fn only_what_changed_is_applied_and_the_rest_can_be_taken_back() {
        let settings = EditorSettings::new("");
        let (a, b) = (Page::new("t:a", "A"), Page::new("t:b", "B"));
        settings.register(Rc::clone(&a) as _);
        settings.register(Rc::clone(&b) as _);
        assert!(settings.is_dirty(), "nothing was applied yet");
        settings.apply();
        assert_eq!((a.applied.get(), b.applied.get()), (1, 1));
        assert!(!settings.is_dirty());
        a.number.set(5);
        assert!(settings.is_dirty());
        settings.apply();
        assert_eq!((a.applied.get(), b.applied.get()), (2, 1));
        a.number.set(6);
        settings.restore();
        assert_eq!((a.number.get(), settings.is_dirty()), (5, false));

        let other = Page::new("t:a", "A");
        settings.register(Rc::clone(&other) as _);
        assert_eq!(
            settings.save(),
            *json!({ "t:a": 1, "t:b": 1 }).as_object().unwrap()
        );
        settings.unregister("t:b");
        assert!(settings.get("t:b").is_none());
        assert_eq!(settings.get("t:a").unwrap().display_name(), "settings.t.a");
    }

    #[test]
    fn a_file_keeps_what_another_editor_wrote() {
        let (file, _scope) = scratch();
        let settings = EditorSettings::new(&file);
        assert_eq!(settings.load_from_file().unwrap(), [""; 0], "there is none");
        let (a, b) = (Page::new("t:a", "A"), Page::new("t:b", "B"));
        settings.register(Rc::clone(&a) as _);
        settings.register(Rc::clone(&b) as _);
        b.number.set(7);
        settings.save_to_file().unwrap();

        let other = EditorSettings::new(&file);
        let page = Page::new("t:a", "A");
        other.register(Rc::clone(&page) as _);
        page.number.set(9);
        other.save_to_file().unwrap();
        assert_eq!(settings.load_from_file().unwrap(), [""; 0]);
        assert_eq!((a.number.get(), b.number.get()), (9, 7));

        // One page that makes no sense does not cost the others.
        std::fs::write(&file, r#"{"t:a": "nine", "t:b": 3}"#).unwrap();
        assert_eq!(settings.load_from_file().unwrap(), ["t:a"]);
        assert_eq!((a.number.get(), b.number.get()), (9, 3));
        std::fs::write(&file, "{").unwrap();
        assert!(settings.load_from_file().is_err());
        assert_eq!(b.number.get(), 3);

        // One that somebody broke by hand is put aside, for there may be more in it than is here.
        std::fs::write(&file, r#"{"t:other": 1,}"#).unwrap();
        settings.save_to_file().unwrap();
        assert_eq!(settings.load_from_file().unwrap(), [""; 0]);
        let aside = std::fs::read_to_string(file.with_file_name("editor.json.broken"));
        assert_eq!(aside.unwrap(), r#"{"t:other": 1,}"#);
    }

    #[test]
    fn pages_are_found_by_their_paths() {
        let settings = EditorSettings::new("");
        for (id, path) in [
            ("t:a", "One"),
            ("t:b", "One.Two"),
            ("t:c", "One"),
            ("t:d", "X.Y"),
        ] {
            settings.register(Page::new(id, path));
        }
        let tree = settings.tree();
        let pages = |node: &TreeNode<String, Pages>| {
            let pages = node.content().unwrap_or_default();
            pages
                .iter()
                .map(|page| page.id().to_owned())
                .collect::<Vec<_>>()
        };
        let one = tree.child(&"One".to_owned()).unwrap();
        assert_eq!(pages(&one), ["t:a", "t:c"]);
        assert_eq!(pages(&one.child(&"Two".to_owned()).unwrap()), ["t:b"]);
        let x = tree.child(&"X".to_owned()).unwrap();
        assert!(pages(&x).is_empty() && x.child(&"Y".to_owned()).is_some());
    }

    #[test]
    fn the_panel_shows_the_page_that_is_selected() {
        let bench = Bench::new();
        let keymap = Keymap::default();
        let _action = keymap.register(EditorAction::new("t:act", |_| true));
        let settings = EditorSettings::new("");
        let behavior = Rc::new(BehaviorSettings::default());
        settings.register(Rc::clone(&behavior) as _);
        settings.register(Rc::new(KeymapSettings::new(&keymap)));
        settings.apply();
        let panel = settings.panel(&bench.tools);
        let root = bench.kit.element("root", "width: 100%; height: 100%");
        root.add_child(&panel);
        let ui = bench.kit.run(&root, 350, 260, "");
        type Tree = TreeList<TreeNode<String, Pages>>;
        let tree = parts::<Tree>(&panel).remove(0);
        ui.settle();
        for row in tree.children() {
            let width = row.children()[1].size().x;
            assert!(width > 0.0, "the name of a page has the room there is");
        }
        let select = |page: &str| {
            let node = settings.tree().child(&page.to_owned()).unwrap();
            // The tree there is has nodes of its own.
            let root = of::<Tree>(&tree).root().unwrap();
            let node = root.child(node.key()).unwrap();
            of::<Tree>(&tree).set_selected([node], true);
            ui.settle();
        };
        select("Behavior");
        let field = parts::<TextField>(&panel).remove(0);
        type_into(&field, "50");
        assert_eq!(behavior.get().recent_project_count, 50);
        type_into(&field, "51");
        assert_eq!(behavior.get().recent_project_count, 50);
        assert!(settings.is_dirty());
        settings.restore();
        assert_eq!(behavior.get().recent_project_count, 10);

        select("Keymap");
        assert_eq!(parts::<KeymapPage>(&panel).len(), 1);
        of::<Tree>(&tree).set_selected([], true);
        assert!(parts::<KeymapPage>(&panel).is_empty());
    }
}
