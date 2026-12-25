//! The browser over a game with a few files in it, and an editor around it.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::editor::project::{Project, ProjectType};
use crate::editor::resource::ResourceKind;
use crate::editor::resource::fixture::{Desk, Folders, answer, choose, dialogs, entries, press};
use crate::gui::ui::elements::edit::keys;
use crate::gui::ui::elements::fixture::{Bench, CTRL, NONE, SHIFT, TestGame, drag, of};
use crate::gui::ui::elements::menu::Menu;
use crate::gui::ui::elements::text_field::TextField;
use crate::gui::ui::util::{MenuBuilder, MenuKey, MenuNode};
use crate::gui::ui::widget::ModularUI;
use crate::utils::data::CompoundTag;

/// In `ldlib2`: the folders `colors`, with `blue`, `green` and `red` in it and a folder `dark` with `navy`,
/// and `other` with nothing in it; and in the folder itself the texture `sky`, `notes.txt`, and `broken`,
/// which is no colour.
struct Fixture {
    folders: Folders,
    desk: Rc<Desk>,
    game: TestGame,
    bench: Bench,
    colors: Rc<ResourceLibrary>,
    browser: UIElement,
    ui: ModularUI,
}

impl Fixture {
    fn new(test: &str) -> Self {
        let folders = Folders::new(test);
        for (name, color) in [("red", 1), ("green", 22), ("blue", 333), ("dark/navy", 4)] {
            let file = format!("ldlib2/colors/{name}.color.json");
            folders.resource(&file, "color", json!(color));
        }
        folders.resource("ldlib2/sky.texture.json", "texture", json!("#ff0000ff"));
        folders.write("ldlib2/notes.txt", "notes");
        folders.write("ldlib2/broken.color.json", "{");
        fs::create_dir_all(folders.path("ldlib2/other")).unwrap();
        let files = Rc::clone(&folders.files);
        Self::over(folders, files)
    }

    fn over(folders: Folders, files: Rc<AssetFiles>) -> Self {
        let game = TestGame::default();
        let bench = Bench::with(game.clone());
        let colors = ResourceLibrary::new(ResourceKind::colors(), &files);
        let mut resources = Resources::default();
        resources.add(&colors);
        resources.add(&ResourceLibrary::new(ResourceKind::textures(), &files));
        let desk = Rc::new(Desk::default());
        let host: Rc<dyn ResourceHost> = Rc::clone(&desk) as _;
        let root = Path::new("ldlib2");
        let browser = AssetBrowser::new(&bench.tools, &host, &files, resources, root);
        let browser = bench.tools.element(browser);
        let root = bench.kit.element("root", "width: 100%; height: 100%");
        root.add_child(&browser);
        let ui = bench.kit.run(&root, 500, 300, "");
        ui.settle();
        Self {
            folders,
            desk,
            game,
            bench,
            colors,
            browser,
            ui,
        }
    }

    fn own(&self) -> &AssetBrowser {
        of(&self.browser)
    }

    fn path(&self, path: &str) -> PathBuf {
        self.folders.path(&format!("ldlib2/{path}"))
    }

    fn open(&self, folder: &str) {
        assert!(self.own().open(&self.path(folder)), "{folder}");
        self.ui.settle();
    }

    /// The names of the files that are shown.
    fn shown(&self) -> String {
        names(&self.own().shown())
    }

    fn selected(&self) -> String {
        names(&self.own().selected())
    }

    fn cell(&self, path: &str) -> UIElement {
        let cell = self.own().grid().unwrap().cell(&self.path(path));
        cell.expect("such a cell")
    }

    fn item(&self, path: &str) -> AssetItem {
        self.own().grid().unwrap().item(&self.path(path)).unwrap()
    }

    fn middle(&self, path: &str) -> (f32, f32) {
        let cell = self.cell(path);
        (cell.position() + cell.size() / 2.0).into()
    }

    /// The row of a folder in the tree.
    fn row(&self, path: &str) -> UIElement {
        let rows = self.own().list().unwrap().rows().into_iter();
        let mut rows = rows.filter(|(node, _)| *node.key() == self.path(path));
        rows.next().expect("such a row").1
    }

    fn rows(&self) -> String {
        let rows = self.own().list().unwrap().rows();
        names(
            &rows
                .iter()
                .map(|(node, _)| node.key().clone())
                .collect::<Vec<_>>(),
        )
    }

    fn key(&self, key: i32) {
        self.ui.key_pressed(key, 0, NONE);
        self.ui.settle();
    }

    fn command(&self, letter: u8) {
        self.ui.key_pressed(i32::from(letter), 0, CTRL);
        self.ui.set_modifiers(NONE);
        self.ui.settle();
    }

    fn type_in(&self, text: &str) {
        text.chars().for_each(|c| {
            self.ui.char_typed(c);
        });
        self.key(keys::ENTER);
    }

    fn ticks(&self, count: u32) {
        (0..count).for_each(|_| self.ui.tick());
        self.ui.settle();
    }

    /// Ticks until the search is done.
    fn wait(&self) {
        let start = Instant::now();
        let own = self.own();
        loop {
            self.ui.tick();
            let is_done = own.running.borrow().as_ref().is_some_and(|own| own.is_done);
            if is_done && own.due.get().is_none() {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "it does not end");
            std::thread::sleep(Duration::from_millis(1));
        }
        self.ui.settle();
    }

    fn crumbs(&self) -> String {
        let crumbs = self.own().crumbs.flatten().into_iter();
        let texts = crumbs.filter_map(|crumb| Some(crumb.widget::<TextElement>()?.value()));
        texts.map(|text| text.0[0].content.clone()).collect()
    }
}

fn names(files: &[PathBuf]) -> String {
    let names: Vec<_> = files.iter().map(|file| name_of(file)).collect();
    let names = names.join(" ");
    names
        .replace(".color.json", "")
        .replace(".texture.json", "")
}

#[test]
fn it_shows_the_folders_and_what_is_in_one_of_them() {
    let fixture = Fixture::new("shows");
    let own = fixture.own();
    assert_eq!(
        fixture.shown(),
        "colors other broken sky",
        "a note is of no use to it"
    );
    assert_eq!(
        (fixture.rows().as_str(), fixture.crumbs().as_str()),
        ("ldlib2", "ldlib2")
    );
    assert_eq!(fixture.item("sky.texture.json").name, "sky");
    assert_eq!(
        fixture.item("sky.texture.json").value.as_deref(),
        Some(&json!("#ff0000ff"))
    );
    let broken = fixture.item("broken.color.json");
    assert_eq!((broken.value, broken.icon.color), (None, Some(RED)));

    // Clicking twice goes into a folder, and the tree goes along.
    let at = Vec2::from(fixture.middle("colors"));
    for _ in 0..2 {
        fixture.ui.mouse_pressed(at, 0);
        fixture.ui.mouse_released(at, 0, Instant::now());
    }
    fixture.ui.settle();
    assert_eq!(fixture.shown(), "dark blue green red");
    assert_eq!(
        (fixture.rows().as_str(), fixture.selected().as_str()),
        ("ldlib2 colors other", "")
    );
    assert_eq!(fixture.crumbs(), "ldlib2/colors");
    let list = own.list().unwrap();
    assert_eq!(list.selected()[0].key(), &fixture.path("colors"));
    // So does clicking in the tree, and on the way there.
    press(&fixture.ui, &fixture.row("other"), 0);
    assert_eq!(
        (own.folder(), fixture.shown()),
        (fixture.path("other"), String::new())
    );
    let first = own.crumbs.children()[0].clone();
    press(&fixture.ui, &first, 0);
    assert_eq!(own.folder(), fixture.path(""));

    assert!(own.reveal(&fixture.path("colors/dark/../dark/navy.color.json")));
    assert_eq!(
        (fixture.shown().as_str(), fixture.selected().as_str()),
        ("navy", "navy")
    );
    assert_eq!(fixture.rows(), "ldlib2 colors dark other");
    for nowhere in ["nobody", "nobody/a.txt", "notes.txt", "../other"] {
        assert!(!own.open(&fixture.path(nowhere)), "{nowhere}");
    }
    assert!(!own.reveal(&fixture.path("nobody.txt")));
}

#[test]
fn an_empty_game_is_an_empty_browser() {
    let folders = Folders::new("nothing-there");
    let files = Rc::clone(&folders.files);
    let fixture = Fixture::over(folders, files);
    let own = fixture.own();
    assert!(fixture.path("").is_dir(), "it was made");
    assert_eq!(
        (fixture.shown().as_str(), fixture.rows().as_str()),
        ("", "ldlib2")
    );
    fixture.command(b'A');
    fixture.key(keys::DELETE);
    assert!(own.selected().is_empty() && dialogs(&fixture.ui).is_empty());
    own.set_query("anything");
    assert_eq!(fixture.shown(), "");
    own.set_global(true);
    fixture.wait();
    assert_eq!(fixture.shown(), "");
    // The folder itself goes, and is there again once something is made in it.
    own.set_query("");
    fs::remove_dir_all(fixture.path("")).unwrap();
    fixture.ticks(POLL_INTERVAL);
    assert_eq!(fixture.shown(), "");
    choose(own.menu(None), "add_resource");
    fixture.ui.settle();
    assert_eq!(
        (fixture.shown().as_str(), fixture.selected().as_str()),
        ("new_res", "new_res")
    );
}

#[test]
fn the_toolbar_says_which_files_and_in_which_order() {
    let fixture = Fixture::new("toolbar");
    let own = fixture.own();
    let tools = fixture.browser.select(".__resource-toolbar_button__");
    press(&fixture.ui, &tools[0], 0);
    assert_eq!(*fixture.game.opened.borrow(), [fixture.path("")]);
    press(&fixture.ui, &tools[1], 0);
    assert_eq!(fixture.shown(), "colors other broken notes.txt sky");
    let sort = |by: &str| {
        choose(own.sort_menu(), by);
        fixture.shown()
    };
    assert_eq!(sort("sort_type"), "colors other broken sky notes.txt");
    assert_eq!(sort("sort_size"), "colors other broken notes.txt sky");
    assert_eq!(sort("sort_descending"), "other colors sky notes.txt broken");
    let menu = "sort_name, sort_type, sort_size, sort_modified, -, sort_ascending, sort_descending";
    assert_eq!(entries(own.sort_menu()), menu);

    // The menu of the kinds stays, and its marks follow.
    press(&fixture.ui, &tools[3], 0);
    let menu = fixture.ui.select("menu").remove(0);
    let marks = || {
        let rows = of::<Menu>(&menu).entries().into_iter();
        // Without the line between them.
        let rows = rows.filter(|(node, _)| *node.key() != MenuKey::CrossLine);
        let marks = rows.map(|(_, row)| menus::mark_of(row).style().background());
        marks.collect::<Vec<_>>()
    };
    let (marked, blank) = (icon("checkbox_marked"), icon("checkbox_blank"));
    assert_eq!(marks()[1..], [marked.clone(), marked.clone()]);
    let entry = |index: usize| of::<Menu>(&menu).entries()[index].1.clone();
    press(&fixture.ui, &entry(2), 0);
    assert_eq!(own.filter().kinds.len(), 1);
    assert!(menu.parent().is_some());
    assert_eq!(marks()[1..], [marked, blank]);
    assert_eq!(fixture.shown(), "other colors broken");
    press(&fixture.ui, &entry(0), 0);
    assert!(own.filter().kinds.is_empty());
    of::<Menu>(&menu).close();

    own.set_look((true, 15));
    fixture.ui.settle();
    assert_eq!(fixture.middle("colors").0, fixture.middle("other").0);
    own.set_query(" BRO ");
    assert_eq!(
        fixture.shown(),
        "other colors broken",
        "folders are always there"
    );
    own.set_query("nobody");
    assert_eq!(fixture.shown(), "other colors");
}

#[test]
fn all_folders_are_searched() {
    let fixture = Fixture::new("global");
    let own = fixture.own();
    fixture.open("other");
    own.set_query("r");
    own.set_global(true);
    assert!(own.is_searching() && fixture.crumbs().contains("search_running"));
    fixture.wait();
    // `other` is a folder, and the rest have it in their names.
    assert_eq!(fixture.shown(), "colors dark other broken green red");
    assert!(fixture.crumbs().contains("search_done"));
    assert_eq!(
        fixture.item("colors/red.color.json").tooltips,
        ["colors/red.color.json"]
    );
    // What is typed next is searched once nothing more is.
    own.set_query("re");
    fixture.ui.tick();
    assert_eq!(fixture.shown(), "colors dark other broken green red");
    fixture.wait();
    assert_eq!(fixture.shown(), "green red");
    own.set_query("nobody");
    fixture.wait();
    assert_eq!((fixture.shown(), own.selected().len()), (String::new(), 0));
    assert!(fixture.crumbs().contains("search_done"));
    let menu = "refresh, -, list, size[small, medium, large, extra_large]";
    assert_eq!(entries(own.menu(None)), menu);

    // Nothing is changed from here. A result leads to where it is.
    own.set_query("navy");
    fixture.wait();
    press(&fixture.ui, &fixture.cell("colors/dark/navy.color.json"), 0);
    assert_eq!(fixture.selected(), "navy");
    fixture.key(keys::DELETE);
    fixture.key(291);
    fixture.command(b'D');
    assert!(dialogs(&fixture.ui).is_empty() && own.shown().len() == 1);
    assert!(fixture.ui.select(".__resource-rename-field__").is_empty());
    let file = fixture.path("colors/dark/navy.color.json");
    let menu = "show_in_folder, copy_path, open_folder, -, refresh, -, list, \
                size[small, medium, large, extra_large]";
    assert_eq!(entries(own.menu(Some(&file))), menu);
    // Something is deleted meanwhile, and what was selected stays so while it is searched again.
    fixture
        .folders
        .resource("ldlib2/navy2.color.json", "color", json!(5));
    own.refresh();
    assert_eq!(fixture.shown(), "navy", "until that is done");
    fixture.wait();
    assert_eq!(
        (fixture.shown().as_str(), fixture.selected().as_str()),
        ("navy navy2", "navy")
    );
    own.set_query("");
    assert_eq!(
        own.folder(),
        fixture.path("colors/dark"),
        "to what was picked"
    );
    assert_eq!(
        (fixture.selected().as_str(), own.is_searching()),
        ("navy", false)
    );

    own.set_query("sky");
    fixture.wait();
    fixture.open("colors");
    assert!(!own.is_searching());
    assert_eq!(of::<TextField>(&own.field).raw_text(), "");
    assert_eq!(fixture.shown(), "dark blue green red");
}

#[test]
fn files_are_selected_by_clicks_and_by_a_rectangle() {
    let fixture = Fixture::new("select");
    let own = fixture.own();
    fixture.open("colors");
    press(&fixture.ui, &fixture.cell("colors/blue.color.json"), 0);
    let info = || {
        of::<TextElement>(&own.grid().unwrap().info).value().0[0]
            .content
            .clone()
    };
    assert_eq!(info(), "file(./ldlib2/colors/blue.color.json)");
    fixture.ui.set_modifiers(SHIFT);
    press(&fixture.ui, &fixture.cell("colors/red.color.json"), 0);
    fixture.ui.set_modifiers(NONE);
    assert_eq!(
        (fixture.selected().as_str(), info()),
        (
            "blue green red",
            "editor.resource.selected_count".to_owned(),
        )
    );
    press(&fixture.ui, &fixture.cell("colors/dark"), 0);
    assert_eq!(info(), "./ldlib2/colors/dark");

    let last = fixture.cell("colors/red.color.json");
    let start = (
        last.position().x + last.size().x + 30.0,
        fixture.middle("colors/dark").1,
    );
    drag(
        &fixture.ui,
        start,
        fixture.middle("colors/green.color.json"),
    );
    assert_eq!(fixture.selected(), "green red");
    // One that is drawn where there is nothing.
    drag(&fixture.ui, start, (start.0 + 20.0, start.1 + 20.0));
    assert_eq!((fixture.selected().as_str(), info().as_str()), ("", ""));
    // A rectangle over a folder is no file dropped on it, whatever was dragged before.
    let (red, dark) = (
        fixture.middle("colors/red.color.json"),
        fixture.middle("colors/dark"),
    );
    drag(&fixture.ui, red, start);
    drag(&fixture.ui, start, dark);
    assert_eq!(fixture.selected(), "dark blue green red");
    assert_eq!(fixture.shown(), "dark blue green red");
    assert!(fixture.path("colors/red.color.json").is_file());
}

#[test]
fn a_resource_is_dragged_out_and_any_file_into_a_folder() {
    let fixture = Fixture::new("dragging");
    let own = fixture.own();
    let target = fixture
        .bench
        .kit
        .element("target", "width: 100%; height: 40");
    let got: Rc<RefCell<Vec<Value>>> = Rc::default();
    let files: Rc<RefCell<Vec<DraggedAssets>>> = Rc::default();
    let (values, assets) = (Rc::clone(&got), Rc::clone(&files));
    target.on(EventKind::DragPerform, move |event| {
        let drag = event.drag.as_ref().unwrap();
        values.borrow_mut().extend(drag.object::<Value>().cloned());
        assets
            .borrow_mut()
            .extend(drag.object::<DraggedAssets>().cloned());
    });
    fixture.ui.root().add_child(&target);
    fixture.ui.settle();
    let out = (target.position() + target.size() / 2.0).into();
    drag(&fixture.ui, fixture.middle("sky.texture.json"), out);
    let name = "file(./ldlib2/sky.texture.json)";
    assert_eq!(got.take(), [json!(name)], "by its name, for a texture");
    drag(&fixture.ui, fixture.middle("broken.color.json"), out);
    let broken = DraggedAssets(vec![fixture.path("broken.color.json")]);
    assert_eq!((files.take(), got.take()), (vec![broken], vec![]));
    fixture.command(b'A');
    drag(&fixture.ui, fixture.middle("sky.texture.json"), out);
    assert_eq!(files.take()[0].0.len(), 4);

    // One resource, onto a folder beside it.
    let folder = fixture.cell("colors");
    fixture
        .ui
        .mouse_moved(fixture.middle("sky.texture.json").into());
    press(&fixture.ui, &fixture.cell("sky.texture.json"), 0);
    fixture
        .ui
        .mouse_pressed(fixture.middle("sky.texture.json").into(), 0);
    fixture.ui.mouse_moved(fixture.middle("other").into());
    fixture.ui.mouse_moved(fixture.middle("colors").into());
    assert_eq!(own.drop_light.parent(), Some(folder));
    fixture
        .ui
        .mouse_released(fixture.middle("colors").into(), 0, Instant::now());
    fixture.ui.settle();
    assert_eq!(
        (own.drop_light.parent(), fixture.shown().as_str()),
        (None, "colors other broken")
    );
    assert!(fixture.path("colors/sky.texture.json").is_file());
    fixture.desk.undo();
    assert_eq!(fixture.shown(), "colors other broken sky");
    fixture.desk.redo();
    assert_eq!(fixture.shown(), "colors other broken");

    // Several onto the tree, and a folder out of that. It does not go into itself.
    fixture.open("colors");
    fixture.command(b'A');
    let at = |element: &UIElement| (element.position() + Vec2::new(14.0, 5.0)).into();
    drag(
        &fixture.ui,
        fixture.middle("colors/red.color.json"),
        at(&fixture.row("other")),
    );
    assert_eq!(fixture.shown(), "");
    fixture.open("other/dark");
    fixture.open("other");
    assert_eq!(fixture.shown(), "dark blue green red sky");
    let dark = fixture.row("other/dark");
    drag(&fixture.ui, at(&dark), at(&dark));
    drag(&fixture.ui, at(&fixture.row("other")), at(&dark));
    assert!(fixture.path("other/dark").is_dir());
    drag(&fixture.ui, at(&dark), at(&fixture.row("colors")));
    assert!(fixture.path("colors/dark/navy.color.json").is_file());
    drag(
        &fixture.ui,
        at(&fixture.row("")),
        at(&fixture.row("colors")),
    );
    assert!(fixture.path("").is_dir(), "a root stays");
}

#[test]
fn a_move_is_taken_back_and_done_again_with_the_same_files() {
    let fixture = Fixture::new("moving");
    let own = fixture.own();
    let (sky, other) = (fixture.path("sky.texture.json"), fixture.path("other"));
    let notes = fixture.path("notes.txt");
    own.move_files(&[notes.clone(), sky.clone(), fixture.path("")], &other);
    assert!(other.join("notes.txt").is_file() && other.join("sky.texture.json").is_file());
    // Somebody takes the place of one meanwhile. It is neither written over nor moved.
    fs::write(&notes, "another").unwrap();
    fixture.desk.undo();
    let read = |path: &str| fs::read_to_string(fixture.path(path)).unwrap_or_default();
    assert_eq!(
        (read("notes.txt").as_str(), read("notes (1).txt").as_str()),
        ("another", "notes")
    );
    assert!(sky.is_file() && dialogs(&fixture.ui).is_empty());
    fixture.desk.redo();
    assert_eq!(
        (
            read("notes.txt").as_str(),
            read("other/notes (1).txt").as_str()
        ),
        ("another", "notes",)
    );
    // One that is gone by then keeps the other from nothing.
    fs::remove_file(other.join("notes (1).txt")).unwrap();
    fixture.desk.undo();
    assert!(sky.is_file() && dialogs(&fixture.ui).len() == 1);
}

#[test]
fn what_is_open_follows_its_file() {
    let fixture = Fixture::new("following");
    let own = fixture.own();
    fixture.open("colors");
    let red = fixture.path("colors/red.color.json");
    let (provider, path) = own.behaviors.find(&fixture.colors, &red).unwrap();
    let open = fixture.colors.open(&provider, &path);
    let file = || open.path().file(&fixture.folders.files.mounts).unwrap();
    own.copy(std::slice::from_ref(&red), true);
    own.paste_into(&fixture.path("other"));
    assert_eq!(file(), fixture.path("other/red.color.json"));
    own.move_files(&[fixture.path("other")], &fixture.path("colors"));
    assert_eq!(file(), fixture.path("colors/other/red.color.json"));
    open.save(json!(9)).unwrap();
    assert!(!red.exists(), "or it would be there twice");
    fixture.desk.undo();
    assert_eq!(file(), fixture.path("other/red.color.json"));
    assert_eq!(open.value().as_deref(), Some(&json!(9)));
    own.rename(&fixture.path("other"));
    answer(&fixture.ui, Some("things"));
    assert_eq!(file(), fixture.path("things/red.color.json"));
}

struct Letters(RefCell<Vec<(char, PathBuf)>>);

impl DropHandler for Letters {
    fn accepts(&self, drag: &Drag, _: &Path) -> bool {
        drag.object::<char>().is_some()
    }

    fn put(&self, drag: &Drag, folder: &Path) {
        let letter = *drag.object::<char>().unwrap();
        self.0.borrow_mut().push((letter, folder.to_owned()));
        fs::write(folder.join(format!("{letter}.color.json")), "").unwrap();
    }
}

#[test]
fn something_else_can_be_dropped_on_a_folder() {
    let fixture = Fixture::new("handler");
    let own = fixture.own();
    let letters = Rc::new(Letters(RefCell::default()));
    let handler: Rc<dyn DropHandler> = Rc::clone(&letters) as _;
    let throw = |to: (f32, f32)| {
        fixture.ui.mouse_moved(Vec2::ZERO);
        fixture
            .browser
            .start_drag(Drag::new('x', Texture::default()));
        fixture.ui.mouse_moved(to.into());
        fixture.ui.mouse_released(to.into(), 0, Instant::now());
        fixture.ui.settle();
    };
    throw(fixture.middle("other"));
    assert!(letters.0.borrow().is_empty());
    own.add_drop_handler(Rc::clone(&handler));
    throw(fixture.middle("other"));
    throw(fixture.middle("sky.texture.json"));
    let places = [fixture.path("other"), fixture.path("")].map(|folder| ('x', folder));
    assert_eq!(letters.0.take(), places);
    assert_eq!(fixture.shown(), "colors other broken sky x");
    assert!(own.remove_drop_handler(&handler) && !own.remove_drop_handler(&handler));
    throw(fixture.middle("other"));
    assert!(letters.0.borrow().is_empty());
}

#[test]
fn a_file_is_renamed_in_its_cell() {
    let fixture = Fixture::new("renaming");
    let own = fixture.own();
    own.set_filter(AssetFilter {
        shows_all: true,
        ..AssetFilter::default()
    });
    fixture.ui.settle();
    let sky = fixture.path("sky.texture.json");
    press(&fixture.ui, &fixture.cell("notes.txt"), 0);
    fixture.key(291);
    fixture.type_in("todo.txt");
    assert_eq!(fixture.shown(), "colors other broken sky todo.txt");
    assert_eq!(fixture.selected(), "todo.txt");
    // Onto a name there is, and nothing happens but that it is said.
    assert!(own.rename(&fixture.path("todo.txt")));
    fixture.type_in("sky.texture.json");
    assert_eq!(dialogs(&fixture.ui).len(), 1);
    answer(&fixture.ui, None);
    assert_eq!(fixture.shown(), "colors other broken sky todo.txt");
    assert!(own.rename(&fixture.path("todo.txt")));
    fixture.type_in("Todo.txt");
    assert_eq!(
        fixture.selected(),
        "Todo.txt",
        "that is the same file on some disks"
    );

    // A resource goes by its panel's rules, and can be taken back.
    fixture.open("colors");
    let red = fixture.path("colors/red.color.json");
    assert!(own.rename(&red));
    fixture.type_in("blue");
    assert_eq!(fixture.shown(), "dark blue blue (1) green");
    assert_eq!(fixture.selected(), "blue (1)");
    fixture.desk.undo();
    fixture.ticks(1);
    assert_eq!(fixture.shown(), "dark blue green red");
    // A folder in the tree has no cell.
    assert!(own.rename(&fixture.path("other")));
    answer(&fixture.ui, Some("things"));
    assert!(fixture.path("things").is_dir() && !fixture.path("other").exists());
    // The open one is gone then, and the root is what there is.
    assert!(own.rename(&fixture.path("colors")));
    answer(&fixture.ui, Some("paint"));
    assert_eq!(
        (own.folder(), fixture.shown().as_str()),
        (fixture.path(""), "paint things broken sky Todo.txt",)
    );
    assert!(!own.rename(&fixture.path("")) && sky.is_file());
}

#[test]
fn what_is_selected_is_deleted_after_asking() {
    let fixture = Fixture::new("deleting");
    let own = fixture.own();
    fixture.open("colors");
    press(&fixture.ui, &fixture.cell("colors/green.color.json"), 0);
    fixture.key(keys::DELETE);
    assert!(fixture.path("colors/green.color.json").is_file(), "not yet");
    answer(&fixture.ui, None);
    assert_eq!(
        (fixture.shown().as_str(), fixture.selected().as_str()),
        ("dark blue red", "")
    );
    fixture.desk.undo();
    fixture.ticks(1);
    assert_eq!(fixture.shown(), "dark blue green red");

    // Resources come back, and a folder does not.
    press(&fixture.ui, &fixture.cell("colors/red.color.json"), 0);
    fixture.command(b'A');
    fixture.key(keys::DELETE);
    answer(&fixture.ui, None);
    assert_eq!(fixture.shown(), "");
    fixture.desk.undo();
    fixture.ticks(1);
    assert_eq!(fixture.shown(), "blue green red");
    // One that is not a resource after all.
    fixture.open("");
    assert!(own.delete(&[fixture.path("broken.color.json")]));
    let reject = dialogs(&fixture.ui)[0]
        .select(".__reject-button__")
        .remove(0);
    press(&fixture.ui, &reject, 0);
    assert_eq!(fixture.shown(), "colors other broken sky");
    own.delete(&[fixture.path("broken.color.json")]);
    answer(&fixture.ui, None);
    assert_eq!(fixture.shown(), "colors other sky");
    assert!(!own.delete(&[]) && !own.delete(&[fixture.path("")]));
    assert!(!own.delete(&[fixture.path("nobody")]));
}

#[test]
fn files_are_copied_cut_and_pasted() {
    let fixture = Fixture::new("clipboard");
    let own = fixture.own();
    fixture.open("colors");
    fixture.command(b'V');
    assert_eq!(
        fixture.shown(),
        "dark blue green red",
        "there is nothing to paste"
    );
    press(&fixture.ui, &fixture.cell("colors/red.color.json"), 0);
    fixture.command(b'C');
    fixture.command(b'V');
    assert_eq!(fixture.shown(), "dark blue green red red (1)");
    fixture.command(b'D');
    assert_eq!(fixture.shown(), "dark blue green red red (1) red_copy");
    fixture.command(b'X');
    fixture.open("other");
    // The focus is still the grid's.
    fixture.command(b'V');
    assert_eq!(fixture.shown(), "red");
    fixture.command(b'V');
    assert_eq!(fixture.shown(), "red", "what was cut is pasted once");
    assert!(!fixture.path("colors/red.color.json").exists());

    // Somebody else wrote on the clipboard, if only paths.
    own.copy(&[fixture.path("sky.texture.json")], false);
    let copied = fixture.game.clipboard.borrow().clone();
    assert_eq!(
        copied,
        fixture.path("sky.texture.json").display().to_string()
    );
    assert!(own.can_paste());
    fixture.game.clipboard.replace("something else".to_owned());
    assert!(!own.can_paste());
    own.paste_into(&fixture.path("other"));
    assert_eq!(fixture.shown(), "red");
    // A folder is not pasted into itself, and a root is not cut.
    own.copy(&[fixture.path("other")], false);
    own.paste_into(&fixture.path("other"));
    assert_eq!(
        (fixture.shown().as_str(), dialogs(&fixture.ui).len()),
        ("red", 1)
    );
    own.copy(&[fixture.path("")], true);
    own.paste_into(&fixture.path("colors"));
    assert!(fixture.path("").is_dir());
}

struct Notes;

impl Project for Notes {
    fn save(&self) -> CompoundTag {
        CompoundTag::new()
    }

    fn load(&mut self, _: &CompoundTag) {}
}

impl ProjectType for Notes {
    fn name(&self) -> &str {
        "notes"
    }

    fn suffix(&self) -> &str {
        ".txt"
    }

    fn create(&self) -> Box<dyn Project> {
        Box::new(Notes)
    }

    fn append_file_menu(&self, _: &Path, menu: &mut MenuBuilder) {
        menu.leaf("print", || {});
    }
}

#[test]
fn a_file_is_opened_by_whoever_can() {
    let fixture = Fixture::new("opening");
    let own = fixture.own();
    let notes = fixture.path("notes.txt");
    own.activate(&notes);
    own.activate(&fixture.path("broken.color.json"));
    let opened = [notes.clone(), fixture.path("broken.color.json")];
    assert_eq!(fixture.desk.opened.take(), opened);
    fixture.desk.project_type.replace(Some(Rc::new(Notes)));
    own.refresh();
    assert_eq!(
        fixture.shown(),
        "colors other broken notes.txt sky",
        "it is one of the editor's"
    );
    let menu = "copy_path, open, print, rename, -, copy, cut, remove, -, open_folder, -, list, \
                size[small, medium, large, extra_large]";
    assert_eq!(entries(own.menu(Some(&notes))), menu);
    own.activate(&notes);
    assert_eq!(
        (fixture.desk.projects.take(), fixture.desk.opened.take()),
        (vec![notes], vec![])
    );
    own.activate(&fixture.path("sky.texture.json"));
    assert_eq!(fixture.desk.rows.borrow().len(), 1, "in the inspector");
    // What was found is opened in its own folder.
    own.set_global(true);
    own.set_query("navy");
    fixture.wait();
    own.activate(&fixture.path("colors/dark/navy.color.json"));
    assert_eq!(own.folder(), fixture.path("colors/dark"));
    assert_eq!(dialogs(&fixture.ui).len(), 1);
}

#[test]
fn every_place_has_a_menu_of_its_own() {
    let fixture = Fixture::new("menus");
    let own = fixture.own();
    let look = "-, list, size[small, medium, large, extra_large]";
    let new = "new[new_folder, -, color[add_resource], texture[add_resource[";
    let menu = entries(own.menu(None));
    assert!(menu.starts_with(new), "{menu}");
    let rest = format!("-, open_folder, refresh, add_provider[color, texture], {look}");
    assert!(menu.ends_with(&rest), "{menu}");
    let folder = format!(
        "new[new_folder], open, -, open_folder, refresh, add_provider[color, texture], \
         -, rename, copy, cut, remove, {look}"
    );
    assert_eq!(entries(own.menu(Some(&fixture.path("other")))), folder);
    let resource =
        format!("copy_path, edit, rename, -, copy, cut, duplicate, remove, -, open_folder, {look}");
    assert_eq!(
        entries(own.menu(Some(&fixture.path("sky.texture.json")))),
        resource
    );
    let broken = format!("copy_path, rename, -, copy, cut, remove, -, open_folder, {look}");
    assert_eq!(
        entries(own.menu(Some(&fixture.path("broken.color.json")))),
        broken
    );
    fixture.command(b'A');
    let several = format!("copy_path, -, copy, duplicate, cut, remove, {look}");
    press(&fixture.ui, &fixture.cell("sky.texture.json"), 0);
    own.grid().unwrap().select_all();
    assert_eq!(
        entries(own.menu(Some(&fixture.path("other")))),
        several.replace("copy, duplicate, cut", "copy, cut, duplicate",)
    );
    choose(own.menu(Some(&fixture.path("other"))), "copy_path");
    let copied = fixture.game.clipboard.borrow().clone();
    assert!(
        copied.ends_with("\nfile(./ldlib2/sky.texture.json)"),
        "{copied}"
    );
    own.copy(&[fixture.path("notes.txt")], false);
    assert!(entries(own.menu(None)).contains("-, paste, open_folder"));
    press(&fixture.ui, &fixture.row(""), 1);
    let menu = fixture.ui.select("menu").remove(0);
    let node: MenuNode = of::<Menu>(&menu).entries()[0].0.clone();
    assert!(!node.is_leaf());
    of::<Menu>(&menu).close();

    choose(own.menu(None), "new_folder");
    answer(&fixture.ui, Some("other"));
    assert_eq!(dialogs(&fixture.ui).len(), 1, "there is one");
    answer(&fixture.ui, None);
    choose(own.menu(None), "new_folder");
    answer(&fixture.ui, Some("more"));
    assert_eq!(
        (fixture.shown().as_str(), fixture.selected().as_str()),
        ("colors more other broken sky", "more",)
    );
}

#[test]
fn a_folder_is_given_to_a_kind_and_shares_its_resources() {
    let fixture = Fixture::new("provider");
    let own = fixture.own();
    fixture.open("colors");
    let red = fixture.path("colors/red.color.json");
    let path = ResourcePath::of_file(&fixture.folders.files.mounts, &red).unwrap();
    // Before, too, everybody gets what is shown here.
    let shown = fixture.item("colors/red.color.json").value.unwrap();
    assert!(Rc::ptr_eq(&shown, &fixture.colors.get(&path).unwrap()));
    let before = fixture.colors.providers().len();
    choose(own.menu(None), "color");
    fixture.ui.settle();
    assert_eq!(fixture.colors.providers().len(), before + 1);
    assert!(entries(own.menu(None)).contains("add_provider[texture]"));
    // One changed there is changed here.
    let provider = fixture.colors.provider_of(&fixture.path("colors")).unwrap();
    provider.set(&path, json!(7)).unwrap();
    fixture.ticks(1);
    let shown = fixture.item("colors/red.color.json").value.unwrap();
    assert_eq!(*shown, json!(7));
    // Without the kind it is just a file.
    own.set_resources(Resources::default());
    assert_eq!(fixture.shown(), "dark");
}

#[test]
fn the_disk_is_followed() {
    let fixture = Fixture::new("follow");
    let own = fixture.own();
    press(&fixture.ui, &fixture.cell("sky.texture.json"), 0);
    let kept = fixture.cell("sky.texture.json");
    fixture
        .folders
        .resource("ldlib2/new.color.json", "color", json!(1));
    fs::create_dir(fixture.path("made")).unwrap();
    fixture.ticks(POLL_INTERVAL + 1);
    assert_eq!(fixture.shown(), "colors made other broken new sky");
    assert_eq!(
        (fixture.cell("sky.texture.json"), fixture.selected()),
        (kept, "sky".to_owned())
    );
    fixture
        .folders
        .resource("ldlib2/broken.color.json", "color", json!(12_345));
    fixture.ticks(40);
    let value = fixture.item("broken.color.json").value;
    assert_eq!(value.as_deref(), Some(&json!(12_345)), "it is not any more");
    fixture.open("made");
    fs::remove_dir(fixture.path("made")).unwrap();
    fixture.ticks(POLL_INTERVAL + 1);
    assert_eq!(own.folder(), fixture.path(""));
}

#[test]
fn what_a_mod_has_is_locked_until_it_is_overridden() {
    let folders = Folders::with_pack("locked", &["color"]);
    folders.resource("pack/demo/colors/red.color.json", "color", json!(1));
    folders.resource("source/own.color.json", "color", json!(2));
    let mut files = (*folders.packed()).clone();
    files
        .mounts
        .mount("mine", &folders.path("source"), "Mine")
        .unwrap();
    let fixture = Fixture::over(folders, Rc::new(files));
    let own = fixture.own();
    // The mount is a root of its own, by the name of the namespace.
    assert_eq!(own.roots().len(), 2);
    let texts = own.tree.flatten().into_iter();
    let texts = texts.filter_map(|text| Some(text.widget::<TextElement>()?.value()));
    let texts: Vec<_> = texts.map(|text| text.0[0].content.clone()).collect();
    assert_eq!(texts, ["ldlib2", "mine"]);
    assert!(own.open(&fixture.folders.path("source")));
    assert_eq!(
        (fixture.shown().as_str(), fixture.crumbs().as_str()),
        ("own", "mine")
    );

    fixture.open("assets/demo/colors");
    let red = fixture.path("assets/demo/colors/red.color.json");
    let item = fixture.item("assets/demo/colors/red.color.json");
    assert!(item.is_packed && item.value.is_some() && item.tooltips.len() == 1);
    let menu = "copy_path, -, copy, override, duplicate, -, open_folder, copy_color";
    let menu = menu.replace("open_folder, ", "");
    let locked = entries(own.menu(Some(&red)));
    assert!(locked.starts_with(&menu), "{locked}");
    assert!(!own.rename(&red) && !own.delete(std::slice::from_ref(&red)));
    own.copy(std::slice::from_ref(&red), true);
    assert!(!own.can_paste(), "nor cut");
    own.duplicate(std::slice::from_ref(&red));
    assert_eq!(fixture.shown(), "red red_copy");
    choose(own.menu(Some(&red)), "override");
    assert!(!fixture.item("assets/demo/colors/red.color.json").is_packed && red.is_file());
    // One's own can be deleted, and then the mod's is back.
    assert!(own.delete(std::slice::from_ref(&red)));
    answer(&fixture.ui, None);
    assert!(fixture.item("assets/demo/colors/red.color.json").is_packed && !red.exists());
}

#[test]
fn files_from_outside_are_copied_or_read() {
    let fixture = Fixture::new("outside-files");
    let own = fixture.own();
    fixture
        .folders
        .resource("desk/Pink.color.json", "color", json!(8));
    fixture.folders.write("desk/a.txt", "a");
    let files = |names: &[&str]| -> Vec<PathBuf> {
        let names = names
            .iter()
            .map(|name| fixture.folders.path(&format!("desk/{name}")));
        names.collect()
    };
    let drop = |names: &[&str], on: (f32, f32)| {
        fixture.ui.files_dropped(on.into(), files(names));
        fixture.ui.settle();
    };
    drop(&["Pink.color.json", "a.txt"], fixture.middle("other"));
    assert_eq!(fixture.cell("other").select(".__drop-flash__").len(), 1);
    let menu = fixture.ui.select("menu").remove(0);
    assert_eq!(of::<Menu>(&menu).entries().len(), 1, "only to be copied");
    of::<Menu>(&menu).close();
    let both = files(&["Pink.color.json", "a.txt"]);
    let folder = fixture.path("other");
    assert_eq!(entries(own.drop_menu(&both, &folder)), "drop_copy");
    choose(own.drop_menu(&both, &folder), "drop_copy");
    assert!(folder.join("a.txt").is_file() && folder.join("Pink.color.json").is_file());
    let here = fixture.path("");
    assert_eq!(
        entries(own.drop_menu(&both, &here)),
        "drop_copy, drop_import"
    );
    choose(own.drop_menu(&both, &here), "drop_import");
    assert_eq!(
        (fixture.shown().as_str(), fixture.selected().as_str()),
        ("colors other broken Pink sky", "Pink",)
    );
    drop(&["."], fixture.middle("other"));
    assert_eq!(dialogs(&fixture.ui).len(), 1, "a folder is not taken");
}

#[test]
fn a_large_folder_has_pictures_of_the_first_few_only() {
    let folders = Folders::new("large");
    for index in 0..PREVIEW_LIMIT + 3 {
        let file = format!("ldlib2/{index:04}.color.json");
        folders.resource(&file, "color", json!(index));
    }
    folders.write("ldlib2/9999.color.json", "{");
    let files = Rc::clone(&folders.files);
    let fixture = Fixture::over(folders, files);
    let shown = fixture.own().shown();
    assert_eq!(shown.len(), PREVIEW_LIMIT + 4);
    let items = shown
        .iter()
        .map(|file| fixture.own().grid().unwrap().item(file).unwrap());
    let items: Vec<_> = items.collect();
    let previews = items.iter().filter(|item| item.value.is_some());
    assert_eq!(previews.count(), PREVIEW_LIMIT);
    // The others were not read, so nobody knows yet that one is broken.
    let rest = &items[PREVIEW_LIMIT..];
    assert!(rest.iter().all(|item| item.icon.color != Some(RED)));
    // It is not listed again and again because of that.
    fixture.ticks(1);
    let (first, last) = (&shown[0], &shown[PREVIEW_LIMIT + 3]);
    let cells = |file| fixture.own().grid().unwrap().cell(file);
    let before = (cells(first), cells(last));
    fixture.ticks(POLL_INTERVAL * 2);
    assert_eq!((cells(first), cells(last)), before);
    // It is deleted as the file that it is.
    assert!(fixture.own().delete(std::slice::from_ref(last)));
    answer(&fixture.ui, None);
    assert!(!last.exists() && fixture.desk.len() == 0);
}

#[test]
fn it_is_not_held_by_what_is_in_it() {
    let fixture = Fixture::new("weak");
    fixture.own().set_global(true);
    fixture.own().set_query("a");
    fixture.wait();
    fixture.own().set_query("");
    fixture.ui.settle();
    let Fixture {
        browser, ui, bench, ..
    } = fixture;
    let all: Vec<_> = browser.flatten().iter().map(UIElement::downgrade).collect();
    browser.remove_self();
    ui.settle();
    ui.frame(Instant::now());
    drop((browser, ui, bench));
    let held = all.iter().filter_map(WeakUIElement::upgrade).count();
    assert_eq!(held, 0);
}
