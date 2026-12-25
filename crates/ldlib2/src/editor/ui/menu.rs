//! `editor.ui.menu` — `MenuTab`, `FileMenu` and `ViewMenu`: the words at the top left, and what opens from
//! them.
//!
//! In Java each is a class with a method that makes its menu, and a list of whoever adds to that. A
//! [`MenuTab`] is both as data: two functions, for what comes before and after what is added, and the list.
//! It is built anew whenever it opens, so it says what is true then.
//!
//! What `FileMenu` knows about projects, which type a file is of and how to open one, is asked by others as
//! well, and is the [`Editor`]'s.
//!
//! # Deviations
//!
//! - `registerNewMenuCreator` is gone. [`MenuTab::on_open`] can add to the branch `new` itself, for a branch
//!   goes on with the one of that name.
//! - Two recent files whose names and folders are called the same have their paths after them. In Java the
//!   second takes the place of the first.
//! - The scale that is ticked in the game's own window is the one the editor was given. What the player has
//!   set for the game is not asked for.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::rc::Rc;

use glam::Vec2;

use super::floating::scale_entries;
use super::shell::{Editor, with_editor};
use crate::editor::keymap::actions;
use crate::editor::settings::pages::FOLLOW_GAME;
use crate::gui::ui::elements::Toolkit;
use crate::gui::ui::elements::keywords::{Horizontal, Vertical};
use crate::gui::ui::elements::skin::{self, icon, texture};
use crate::gui::ui::elements::text::TextElement;
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::util::MenuBuilder;
use crate::gui::ui::widget::{EventKind, UIElement};
use crate::syncdata::Subscription;

/// What a [`MenuTab`] has by itself.
type Part = fn(&Editor, &mut MenuBuilder);
type Added = Rc<dyn Fn(&Editor, &mut MenuBuilder)>;

/// `MenuTab`.
pub struct MenuTab {
    /// `getComponent`, a translation key.
    pub name: String,
    /// `createDefaultMenu`.
    start: Part,
    /// What `createMenu` puts after what was added.
    end: Part,
    added: Rc<RefCell<Vec<(u64, Added)>>>,
    next: Cell<u64>,
}

impl MenuTab {
    /// One with nothing in it, for [`Self::on_open`] to fill.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            start: |_, _| {},
            end: |_, _| {},
            added: Rc::default(),
            next: Cell::new(0),
        }
    }

    /// `new FileMenu(editor)`.
    pub(super) fn file() -> Self {
        Self {
            start: file_start,
            end: file_end,
            ..Self::new("editor.file")
        }
    }

    /// `new ViewMenu(editor)`.
    pub(super) fn view() -> Self {
        Self {
            start: view_start,
            ..Self::new("editor.view")
        }
    }

    /// `registerMenuCreator` — adds to the menu whenever it opens, or takes something out. Until
    /// unsubscribed.
    pub fn on_open(&self, add: impl Fn(&Editor, &mut MenuBuilder) + 'static) -> Subscription {
        let id = self.next.get();
        self.next.set(id + 1);
        self.added.borrow_mut().push((id, Rc::new(add)));
        let added = Rc::downgrade(&self.added);
        Subscription::new(move || {
            if let Some(added) = added.upgrade() {
                added.borrow_mut().retain(|(other, _)| *other != id);
            }
        })
    }

    /// `createMenu`.
    pub fn build(&self, editor: &Editor) -> MenuBuilder {
        let mut menu = MenuBuilder::default();
        (self.start)(editor, &mut menu);
        let added = self.added.borrow().clone();
        for (_, add) in added {
            add(editor, &mut menu);
        }
        (self.end)(editor, &mut menu);
        menu
    }

    /// `createMenuTab` — the word to click.
    pub(super) fn element(self: &Rc<Self>, kit: &Toolkit, own: &UIElement) -> UIElement {
        let element = kit.element(TextElement::new(kit));
        element.add_class("__editor_menu-tab__");
        let style = element.style();
        style.set(P::ADAPTIVE_WIDTH, true);
        style.set(P::HORIZONTAL_ALIGN, Horizontal::Center);
        style.set(P::VERTICAL_ALIGN, Vertical::Center);
        let layout = element.layout();
        layout
            .height(Length::Percent(100.0))
            .padding_horizontal(2.0);
        if let Some(text) = element.widget::<TextElement>() {
            text.set_text(self.name.as_str());
        }
        for (kind, look) in [
            (EventKind::MouseEnter, texture(skin::T_WHITE)),
            (EventKind::MouseLeave, Texture::default()),
        ] {
            element.on_capture(kind, move |event| {
                event.current.style().set_background(look.clone());
            });
        }
        let (tab, own) = (Rc::clone(self), own.downgrade());
        element.on(EventKind::MouseDown, move |event| {
            let own = own.upgrade();
            if let Some(editor) = own.as_ref().and_then(UIElement::widget::<Editor>)
                && let Some(ui) = event.current.ui()
            {
                let under = event.current.position() + Vec2::Y * event.current.size();
                let at = event.current.local_to_world();
                let at = at.transform_point3(under.extend(0.0)).truncate();
                editor.open_menu_in(&ui, tab.build(editor), at);
            }
        });
        element
    }
}

/// `FileMenu.createDefaultMenu`.
fn file_start(editor: &Editor, menu: &mut MenuBuilder) {
    let Some(own) = editor.own.get() else {
        return;
    };
    let lang = editor.kit.game.localization();
    let label = |id, key| editor.keymap.menu_label(&lang, id, key);
    menu.branch("ldlib.gui.editor.menu.new", |menu| {
        for kind in &editor.options.project_types {
            let made = Rc::clone(kind);
            let new = with_editor(&own, move |editor| {
                editor.load_project(&made, made.new_project(), None);
            });
            menu.leaf((kind.icon(), kind.name()), new);
        }
    });
    let open = label(actions::OPEN_PROJECT, "ldlib.gui.editor.menu.open");
    let ask = with_editor(&own, |editor| {
        editor.ask_for_project();
    });
    menu.leaf((icon("open_file"), open.as_str()), ask);
    recent_projects(editor, &own, menu);
    menu.cross_line();
    if let Some(open) = editor.project() {
        if open.file.is_some() {
            let name = label(actions::SAVE, "ldlib.gui.editor.tips.save");
            let save = with_editor(&own, |editor| editor.save_project(None, true));
            menu.leaf((icon("save"), name.as_str()), save);
        }
        let name = label(actions::SAVE_AS, "ldlib.gui.editor.tips.save_as");
        let save = with_editor(&own, |editor| editor.save_project_as(None));
        menu.leaf((icon("save"), name.as_str()), save);
    }
    menu.cross_line();
}

fn text_of(name: Option<&OsStr>) -> Cow<'_, str> {
    name.unwrap_or_default().to_string_lossy()
}

/// `appendRecentProjects`.
fn recent_projects(editor: &Editor, own: &UIElement, menu: &mut MenuBuilder) {
    let limit = usize::try_from(editor.behavior.get().recent_project_count).unwrap_or(0);
    let (store, kinds) = (&editor.options.store, &editor.options.project_types);
    // A list that cannot be read is no reason not to open the menu.
    let recent = store.recent_projects(kinds).unwrap_or_default();
    if recent.is_empty() || limit == 0 {
        return;
    }
    let key = (icon("history"), "ldlib.gui.editor.menu.recent_projects");
    menu.branch(key, |menu| {
        let mut names = Vec::new();
        for file in recent.into_iter().take(limit) {
            let folder = text_of(file.parent().and_then(|folder| folder.file_name()));
            let mut name = format!("{} ({folder})", text_of(file.file_name()));
            if names.contains(&name) {
                name = format!("{} ({})", text_of(file.file_name()), file.display());
            }
            names.push(name.clone());
            let kind = editor.project_type_of(&file);
            let picture = kind.map_or_else(|| icon("file"), |kind| kind.icon_of(&file));
            let open = with_editor(own, move |editor| {
                editor.open_project(&file);
            });
            // It is a name, and a `%` in it is one.
            menu.leaf((picture, name.replace('%', "%%").as_str()), open);
        }
        menu.cross_line();
        let clear = with_editor(own, |editor| {
            let options = &editor.options;
            let cleared = options.store.clear_recent_projects(&options.project_types);
            editor.complain(cleared);
        });
        let key = "ldlib.gui.editor.menu.recent_projects.clear";
        menu.leaf((icon("remove"), key), clear);
    });
}

/// `FileMenu.createMenu`, the end of it.
fn file_end(editor: &Editor, menu: &mut MenuBuilder) {
    let Some(own) = editor.own.get() else {
        return;
    };
    let lang = editor.kit.game.localization();
    let label = |id, key| editor.keymap.menu_label(&lang, id, key);
    menu.cross_line();
    let settings = with_editor(&own, |editor| {
        editor.open_settings();
    });
    menu.leaf(
        label(actions::SETTINGS, "editor.settings").as_str(),
        settings,
    );
    menu.cross_line();
    let exit = with_editor(&own, |editor| editor.exit(None));
    menu.leaf(label(actions::CLOSE_EDITOR, "editor.exit").as_str(), exit);
}

/// `ViewMenu.createDefaultMenu` — the scale of the window the editor is in.
fn view_start(editor: &Editor, menu: &mut MenuBuilder) {
    let (Some(own), Some(page)) = (editor.own.get(), editor.appearance()) else {
        return;
    };
    let (most, is_own) = editor.window_scale();
    let least = if is_own { FOLLOW_GAME } else { 0 };
    let current = page.get().screen_scale;
    let own = own.downgrade();
    menu.branch("ldlib.gui.editor.menu.view.window_size", |menu| {
        scale_entries(menu, current, (least, most), move |scale| {
            let mut appearance = page.get();
            appearance.screen_scale = scale;
            page.set(appearance);
            let own = own.upgrade();
            if let Some(editor) = own.as_ref().and_then(UIElement::widget::<Editor>) {
                editor.save_settings();
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::area::tests::{entries, press};
    use super::super::shell::tests::Fixture;
    use super::*;
    use crate::gui::ui::util::{ITreeNode, MenuKey, MenuNode};

    /// Runs the entry of that name, however deep it is.
    fn pick(menu: MenuBuilder, name: &str) {
        let is_it =
            |node: &MenuNode| matches!(node.key(), MenuKey::Entry { name: own, .. } if own == name);
        let root = menu.build();
        let found = root.flatten().into_iter().find(is_it);
        assert!(MenuBuilder::handle(&found.expect("an entry")), "{name}");
    }

    #[test]
    fn the_file_menu_says_what_can_be_done_now() {
        let test = Fixture::new();
        let editor = test.editor();
        let menu = || editor.file_menu.build(editor);
        let bare = [
            "ldlib.gui.editor.menu.new",
            "ui",
            "graph",
            "ldlib.gui.editor.menu.open Ctrl+O",
            "-",
            "editor.settings Ctrl+Alt+S",
            "-",
            "editor.exit",
        ];
        assert_eq!(entries(menu()), bare);
        pick(menu(), "ui");
        assert_eq!(editor.project().unwrap().kind.name(), "ui");
        let names = entries(menu());
        assert!(names.contains(&"ldlib.gui.editor.tips.save_as Ctrl+Shift+S".to_owned()));
        assert!(
            !names.contains(&"ldlib.gui.editor.tips.save Ctrl+S".to_owned()),
            "no file yet"
        );

        let mut added = editor.file_menu.on_open(|_, menu| {
            menu.branch("ldlib.gui.editor.menu.new", |menu| {
                menu.leaf("mine", || {});
            });
            menu.leaf("last", || {});
        });
        let names = entries(menu());
        assert_eq!(
            names[..4],
            ["ldlib.gui.editor.menu.new", "ui", "graph", "mine"]
        );
        let place = |name: &str| names.iter().position(|other| other == name);
        assert!(place("last") < place("editor.settings Ctrl+Alt+S"));
        added.unsubscribe();
        assert!(!entries(menu()).contains(&"mine".to_owned()));
    }

    #[test]
    fn recent_projects_are_opened_from_the_menu() {
        let test = Fixture::new();
        let editor = test.editor();
        let store = &editor.options.store;
        let mut files = Vec::new();
        for folder in ["one/x", "two/x", "three"] {
            let folder = store.projects_folder().join(folder);
            fs::create_dir_all(&folder).unwrap();
            let file = folder.join("100%.ui");
            fs::write(&file, r#"{"data": {}}"#).unwrap();
            store.add_recent_project(&file, "ui", 10).unwrap();
            files.push(file);
        }
        let menu = || editor.file_menu.build(editor);
        let names = entries(menu());
        assert!(
            names.contains(&"100%%.ui (x)".to_owned())
                && names.contains(&"100%%.ui (three)".to_owned())
        );
        let long = names.iter().find(|name| name.contains("one")).unwrap();
        pick(menu(), long);
        assert_eq!(editor.project().unwrap().file.as_ref(), Some(&files[0]));
        pick(menu(), "ldlib.gui.editor.menu.recent_projects.clear");
        assert!(!entries(menu()).contains(&"100%%.ui (x)".to_owned()));
        assert!(
            store
                .recent_projects(&editor.options.project_types)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_scale_is_picked_in_the_view_menu() {
        let test = Fixture::with_windows();
        let editor = test.editor();
        let menu = || editor.view_menu.build(editor);
        let sizes = ["options.guiScale.auto", "1", "2", "3"];
        assert_eq!(entries(menu())[1..], sizes);
        pick(menu(), "2");
        assert_eq!(editor.appearance().unwrap().get().screen_scale, 2);
        assert!(!editor.settings.is_dirty() && editor.settings.file.exists());
    }

    #[test]
    fn a_word_opens_its_menu_under_it() {
        let test = Fixture::new();
        test.editor().add_menu(&Rc::new({
            let tab = MenuTab::new("tools");
            tab.on_open(|_, menu| {
                menu.leaf("hammer", || {});
            });
            tab
        }));
        test.ui.settle();
        let words = test.ui.select(".__editor_menu-tab__");
        assert_eq!(words.len(), 3);
        press(&test.ui, ".__editor_menu-tab__");
        let menu = test.ui.select("menu").remove(0);
        assert_eq!(
            menu.position(),
            words[0].position() + Vec2::Y * words[0].size()
        );
    }
}
