//! The panels, with an editor around them and folders on the disk.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::json;

use super::fixture::{Desk, Folders, answer, choose, dialogs, entries, press};
use super::*;
use crate::gui::ui::elements::fixture::{Bench, CTRL, TestGame, drag, of};
use crate::gui::ui::elements::text::TextElement;
use crate::gui::ui::widget::ModularUI;

const GLOBAL: &str = "ldlib2/assets/ldlib2/resources/global";

/// The panel for all colours, with `red`, `green` and `blue` in the folder for all.
struct Fixture {
    folders: Folders,
    desk: Rc<Desk>,
    game: TestGame,
    bench: Bench,
    library: Rc<ResourceLibrary>,
    panel: UIElement,
    ui: ModularUI,
}

impl Fixture {
    fn new(test: &str) -> Self {
        Self::with(test, ResourceKind::colors())
    }

    fn with(test: &str, kind: ResourceKind) -> Self {
        let folders = Folders::new(test);
        for (name, color) in [("red", 1), ("green", 22), ("blue", 333)] {
            let file = format!("{GLOBAL}/{name}.color.json");
            folders.resource(&file, "color", json!(color));
        }
        let game = TestGame::default();
        let bench = Bench::with(game.clone());
        let library = ResourceLibrary::new(kind, &folders.files);
        let desk = Rc::new(Desk::default());
        let host: Rc<dyn ResourceHost> = Rc::clone(&desk) as _;
        let panel = ResourcePanel::new(&bench.tools, &host, &library);
        let panel = bench.tools.element(panel);
        let root = bench.kit.element("root", "width: 100%; height: 100%");
        root.add_child(&panel);
        let ui = bench.kit.run(&root, 400, 300, "");
        ui.settle();
        Self {
            folders,
            desk,
            game,
            bench,
            library,
            panel,
            ui,
        }
    }

    fn all(&self) -> &ResourcePanel {
        of(&self.panel)
    }

    fn global(&self) -> Rc<Provider> {
        Rc::clone(&self.library.providers()[self.library.built_in_count() - 1])
    }

    /// Shows the folder for all.
    fn open_global(&self) -> UIElement {
        self.all().select(Some(&self.global()));
        self.ui.settle();
        self.all().panel().unwrap()
    }

    fn path(&self, name: &str) -> ResourcePath {
        self.all().provider().unwrap().path_for(name).unwrap()
    }

    fn cell(&self, name: &str) -> UIElement {
        let panel = self.all().panel().unwrap();
        let cell = of::<ProviderPanel>(&panel)
            .grid()
            .unwrap()
            .cell(&self.path(name));
        cell.expect("such a cell")
    }
}

/// The names of what can be seen, and of what is selected.
fn shown(panel: &UIElement) -> (String, String) {
    let panel = of::<ProviderPanel>(panel);
    let names = |paths: Vec<ResourcePath>| {
        let names = paths
            .iter()
            .map(|path| panel.actions.provider.name_of(path));
        names.collect::<Vec<_>>().join(" ")
    };
    (names(panel.paths()), names(panel.selected()))
}

fn text_of(element: &UIElement) -> String {
    let runs = of::<TextElement>(element).value().0;
    runs.into_iter().map(|run| run.content).collect()
}

#[test]
fn the_panel_shows_one_provider_and_switches_to_another() {
    let fixture = Fixture::new("switch");
    let all = fixture.all();
    assert_eq!(all.provider().unwrap().name(), "built-in", "the first");
    let built_in = all.panel().unwrap();
    assert_eq!(of::<ProviderPanel>(&built_in).paths().len(), 40);
    // Colours are a list.
    let (white, black) = (fixture.cell("white"), fixture.cell("black"));
    assert_eq!(white.position().x, black.position().x);

    of::<ProviderPanel>(&built_in).set_search_text("RED");
    fixture.ui.settle();
    assert_eq!(
        shown(&built_in).0,
        "red transparent red bright red transparent bright red"
    );
    let row = fixture.panel.select(".__selected__")[0].clone();
    let other = row.parent().unwrap().children()[1].clone();
    press(&fixture.ui, &other, 0);
    let global = all.panel().unwrap();
    assert_ne!(global, built_in);
    assert_eq!(shown(&global).0, "red", "the search goes along");
    of::<ProviderPanel>(&global).set_search_text("");
    assert_eq!(shown(&global).0, "blue green red");
    let selected = fixture.panel.select(".__selected__");
    assert_eq!(selected, [other]);
    assert!(!built_in.is_displayed() || built_in.ui().is_none());

    // A resource that is looked for is found in whichever has it.
    let white = ResourcePath::parse("built-in(white)").unwrap();
    of::<ProviderPanel>(&global).set_search_text("e");
    assert!(all.locate(None, &white, false));
    assert_eq!(all.provider().unwrap().name(), "built-in");
    assert_eq!(shown(&all.panel().unwrap()).1, "white");
    let nobody = ResourcePath::parse("built-in(nobody)").unwrap();
    assert!(!all.locate(None, &nobody, false));
    assert!(!all.locate(Some(&fixture.global()), &white, false));
}

#[test]
fn a_provider_without_resources_has_nothing_to_select() {
    let mut kind = ResourceKind::textures();
    kind.built_in.clear();
    let fixture = Fixture::with("empty", kind);
    let panel = fixture.all().panel().unwrap();
    assert_eq!(shown(&panel), (String::new(), String::new()));
    let own = of::<ProviderPanel>(&panel);
    let all = "list, size[small, medium, large, extra_large], -, add_resource[";
    assert!(
        entries(own.menu()).starts_with(all),
        "{}",
        entries(own.menu())
    );
    fixture.ui.key_pressed(261, 0, Default::default());
    assert!(dialogs(&fixture.ui).is_empty());
    choose(own.menu(), "rect_texture");
    fixture.ui.settle();
    assert_eq!(shown(&panel), ("new_res".into(), "new_res".into()));
    // Not even a provider.
    let nothing = Folders::new("nothing");
    let kind = ResourceKind {
        built_in: Vec::new(),
        ..ResourceKind::colors()
    };
    let library = ResourceLibrary::new(kind, &nothing.files);
    let host: Rc<dyn ResourceHost> = Rc::new(());
    let empty = ResourcePanel::new(&fixture.bench.tools, &host, &library);
    let empty = fixture.bench.tools.element(empty);
    of::<ResourcePanel>(&empty).select(None);
    assert_eq!(of::<ResourcePanel>(&empty).panel(), None);
}

#[test]
fn what_is_selected_has_a_menu() {
    let fixture = Fixture::new("menu");
    let built_in = fixture.all().panel().unwrap();
    let own = of::<ProviderPanel>(&built_in);
    let view = "list, size[small, medium, large, extra_large], -, ";
    assert_eq!(entries(own.menu()), view.trim_end_matches(", -, "));
    own.select([fixture.path("white")]);
    let kind = "copy_color[int(-1), hex(FFFFFFFF)]";
    assert_eq!(
        entries(own.menu()),
        format!("{view}copy_path, -, copy, {kind}")
    );

    let global = fixture.open_global();
    let own = of::<ProviderPanel>(&global);
    press(&fixture.ui, &fixture.cell("red"), 1);
    assert_eq!(shown(&global).1, "red");
    assert_eq!(fixture.ui.select("menu").len(), 1);
    assert_eq!(
        entries(own.menu()),
        format!(
            "{view}copy_path, edit, rename, -, copy, add_resource, remove, \
             copy_color[int(1), hex(000001)]"
        )
    );
    choose(own.menu(), "copy_path");
    let copied = format!("file(./{GLOBAL}/red.color.json)");
    assert_eq!(*fixture.game.clipboard.borrow(), copied);
    let info = own.grid().unwrap().info.clone();
    assert_eq!(text_of(&info), copied);

    own.select([fixture.path("red"), fixture.path("blue")]);
    assert_eq!(
        entries(own.menu()),
        format!("{view}copy_path, -, copy, add_resource, remove")
    );
    assert_eq!(text_of(&info), "editor.resource.selected_count");
    choose(own.menu(), "copy_path");
    assert_eq!(fixture.game.clipboard.borrow().lines().count(), 2);
}

#[test]
fn resources_are_added_renamed_and_removed_in_place() {
    let fixture = Fixture::new("edit");
    let global = fixture.open_global();
    let own = of::<ProviderPanel>(&global);
    own.set_search_text("gr");
    assert_eq!(shown(&global).0, "green");
    choose(own.menu(), "add_resource");
    assert_eq!(
        shown(&global),
        ("blue green new_res red".into(), "new_res".into())
    );
    assert_eq!(own.search_text(), "", "or it would not be seen");
    fixture.desk.undo();
    fixture.ui.tick();
    assert_eq!(shown(&global), ("blue green red".into(), String::new()));

    // Onto a name there is.
    own.select([fixture.path("red")]);
    choose(own.menu(), "rename");
    fixture.ui.settle();
    let type_in = |text: &str| {
        for c in text.chars() {
            fixture.ui.char_typed(c);
        }
        fixture.ui.key_pressed(257, 0, Default::default());
        fixture.ui.settle();
    };
    type_in("Blue/");
    assert_eq!(
        shown(&global),
        ("blue green lue".into(), "lue".into()),
        "no capitals"
    );
    assert!(own.start_renaming(&fixture.path("lue")));
    type_in("blue");
    assert_eq!(
        shown(&global),
        ("blue (1) blue green".into(), "blue (1)".into())
    );
    assert!(own.start_renaming(&fixture.path("green")));
    type_in("");
    assert_eq!(shown(&global).0, "blue (1) blue green");
    for _ in 0..2 {
        fixture.desk.undo();
    }
    fixture.ui.tick();
    assert_eq!(shown(&global).0, "blue green red");

    // Something that is selected is removed by its key, once that is confirmed.
    press(&fixture.ui, &fixture.cell("green"), 0);
    fixture.ui.set_modifiers(CTRL);
    press(&fixture.ui, &fixture.cell("red"), 0);
    fixture.ui.key_pressed(261, 0, Default::default());
    assert_eq!(
        shown(&global),
        ("blue green red".into(), "green red".into())
    );
    answer(&fixture.ui, None);
    assert_eq!(shown(&global), ("blue".into(), String::new()));
    assert!(!fixture.folders.path(GLOBAL).join("red.color.json").exists());
    fixture.desk.undo();
    fixture.ui.tick();
    assert_eq!(shown(&global).0, "blue green red");
    assert!(!own.start_renaming(&ResourcePath::parse("built-in(white)").unwrap()));
}

#[test]
fn copies_are_shown_where_they_are() {
    let fixture = Fixture::new("copies");
    let built_in = fixture.all().panel().unwrap();
    let own = of::<ProviderPanel>(&built_in);
    own.select([fixture.path("white")]);
    choose(own.menu(), "menu.copy");
    answer(&fixture.ui, Some("snow"));
    let global = fixture.open_global();
    assert_eq!(shown(&global).0, "blue green red snow");
    let own = of::<ProviderPanel>(&global);
    own.select([fixture.path("snow"), fixture.path("red")]);
    choose(own.menu(), "menu.copy");
    answer(&fixture.ui, None);
    let names = "blue green red red_copy snow snow_copy";
    assert_eq!(shown(&global), (names.into(), "snow_copy red_copy".into()));
}

#[test]
fn how_they_are_shown_is_for_the_kind_and_is_remembered() {
    let fixture = Fixture::new("view-settings");
    let global = fixture.open_global();
    let own = of::<ProviderPanel>(&global);
    let sorted = |by: &str| {
        choose(own.sort_menu(), by);
        shown(&global).0
    };
    assert_eq!(sorted("sort_size"), "red green blue");
    assert_eq!(sorted("sort_descending"), "blue green red");
    assert_eq!(sorted("sort_name"), "red green blue");
    let old = fs::File::options()
        .write(true)
        .open(fixture.folders.path(GLOBAL).join("green.color.json"));
    let long_ago = std::time::SystemTime::now() - Duration::from_secs(9_000);
    old.unwrap().set_modified(long_ago).unwrap();
    fixture.global().refresh();
    assert_eq!(
        sorted("sort_modified").split(' ').next_back(),
        Some("green")
    );

    let red = fixture.cell("red");
    choose(own.menu(), "large");
    fixture.ui.settle();
    assert_eq!((fixture.cell("red"), red.size().y), (red, 50.0));
    choose(own.menu(), "editor.list");
    fixture.ui.settle();
    let (red, blue) = (fixture.cell("red"), fixture.cell("blue"));
    assert_eq!((red.size().x, red.position().y), (50.0, blue.position().y));

    // Another panel of the kind follows, and so does the next game.
    fixture.all().select(Some(&fixture.library.providers()[0]));
    let built_in = fixture.all().panel().unwrap();
    let menu = entries(of::<ProviderPanel>(&built_in).sort_menu());
    assert_eq!(
        menu,
        "sort_default, sort_name, -, sort_ascending, sort_descending"
    );
    let again = ResourceLibrary::new(ResourceKind::colors(), &fixture.folders.files);
    let expected = ViewSettings {
        is_list: false,
        cell_width: 50,
        sort: SortMode::Modified,
        is_ascending: false,
    };
    assert_eq!(again.view(), expected);
}

#[test]
fn what_happens_on_the_disk_is_seen_after_a_while() {
    let fixture = Fixture::new("disk");
    let global = fixture.open_global();
    press(&fixture.ui, &fixture.cell("green"), 0);
    let kept = fixture.cell("red");
    let file = format!("{GLOBAL}/pink.color.json");
    fixture.folders.resource(&file, "color", json!(4));
    fs::remove_file(fixture.folders.path(GLOBAL).join("green.color.json")).unwrap();
    for _ in 0..POLL_INTERVAL {
        fixture.ui.tick();
    }
    assert_eq!(shown(&global), ("blue pink red".into(), String::new()));
    assert_eq!(fixture.cell("red"), kept);
    // Written by somebody else, a cell shows the new one.
    let path = fixture.path("red");
    fixture.library.set(&path, json!(5)).unwrap();
    fixture.ui.tick();
    assert_ne!(fixture.cell("red"), kept);
}

#[test]
fn a_resource_is_dragged_out_and_clicked_twice() {
    let fixture = Fixture::new("drag");
    let global = fixture.open_global();
    let got: Rc<RefCell<Vec<Value>>> = Rc::default();
    let picked: Rc<RefCell<Vec<String>>> = Rc::default();
    let log = Rc::clone(&picked);
    fixture.all().on_pick(move |path, value| {
        log.borrow_mut()
            .push(format!("{} {value}", path.provider()));
    });
    let target = fixture
        .bench
        .kit
        .element("target", "width: 100%; height: 40");
    let heard = Rc::clone(&got);
    target.on(EventKind::DragPerform, move |event| {
        let value = event.drag.as_ref().and_then(|drag| drag.object::<Value>());
        heard.borrow_mut().extend(value.cloned());
    });
    fixture.ui.root().add_child(&target);
    fixture.ui.settle();
    let middle =
        |element: &UIElement| -> (f32, f32) { (element.position() + element.size() / 2.0).into() };
    drag(&fixture.ui, middle(&fixture.cell("blue")), middle(&target));
    assert_eq!(got.take(), [json!(333)]);
    assert_eq!(picked.take(), ["file 333"]);
    assert_eq!(shown(&global).1, "blue");

    let at = Vec2::from(middle(&fixture.cell("red")));
    for _ in 0..2 {
        fixture.ui.mouse_pressed(at, 0);
        fixture.ui.mouse_released(at, 0, Instant::now());
    }
    assert_eq!(dialogs(&fixture.ui).len(), 1, "to edit it in");
}

#[test]
fn files_are_dropped_on_a_provider() {
    let fixture = Fixture::new("drop");
    fixture
        .folders
        .resource("Violet.color.json", "color", json!(7));
    fixture.folders.write("note.txt", "");
    let files = |names: &[&str]| -> Vec<PathBuf> {
        names
            .iter()
            .map(|name| fixture.folders.path(name))
            .collect()
    };
    let at = |element: &UIElement| element.position() + element.size() / 2.0;
    let built_in = fixture.all().panel().unwrap();
    fixture
        .ui
        .files_dropped(at(&built_in), files(&["Violet.color.json"]));
    answer(&fixture.ui, None);
    let global = fixture.open_global();
    fixture.ui.files_dropped(at(&global), files(&["note.txt"]));
    assert_eq!(shown(&global).0, "blue green red");
    let dropped = files(&["note.txt", "Violet.color.json", "Violet.color.json"]);
    fixture.ui.files_dropped(at(&global), dropped);
    let names = "blue green red Violet Violet_1";
    assert_eq!(shown(&global), (names.into(), "Violet_1".into()));
    assert_eq!(global.select(".__drop-flash__").len(), 1);
    for _ in 0..FLASH_TICKS {
        fixture.ui.tick();
    }
    assert!(global.select(".__drop-flash__").is_empty());
}

#[test]
fn a_folder_becomes_a_provider_and_stops_being_one() {
    let fixture = Fixture::new("custom");
    let all = fixture.all();
    fixture
        .folders
        .resource("things/a.color.json", "color", json!(1));
    assert_eq!(entries(all.menu()), "new[file]");
    fixture.library.add_folder(Path::new("things")).unwrap();
    fixture.ui.tick();
    assert_eq!(
        all.provider().unwrap().name(),
        "built-in",
        "that is still shown"
    );
    let things = fixture.library.providers().pop().unwrap();
    all.select(Some(&things));
    fixture.ui.settle();
    assert_eq!(shown(&all.panel().unwrap()).0, "a");
    let folder = fixture.panel.select(".__selected__ button").remove(0);
    press(&fixture.ui, &folder, 0);
    assert_eq!(
        *fixture.game.opened.borrow(),
        [fixture.folders.path("things")]
    );

    assert_eq!(entries(all.menu()), "new[file], remove");
    choose(all.menu(), "remove");
    answer(&fixture.ui, None);
    assert_eq!(all.provider().unwrap().name(), "built-in");
    assert_eq!(fixture.library.providers().len(), 2);
    assert!(fixture.folders.path("things/a.color.json").is_file());

    // One is picked among the assets. A file stands for the folder it is in.
    fixture
        .folders
        .resource("ldlib2/assets/demo/b.color.json", "color", json!(1));
    choose(all.menu(), "file");
    let file = fixture.folders.path("ldlib2/assets/demo/b.color.json");
    answer(&fixture.ui, Some(file.to_str().unwrap()));
    assert_eq!(all.provider().unwrap().name(), "demo");
    assert_eq!(shown(&all.panel().unwrap()).0, "b");
}

#[test]
fn a_resource_is_picked_in_a_window() {
    let fixture = Fixture::with("pick", ResourceKind::textures());
    let picked: Rc<RefCell<Vec<Value>>> = Rc::default();
    let open = |now: Value| {
        let log = Rc::clone(&picked);
        let pick: ResourcePicked = Rc::new(move |value| {
            log.borrow_mut().push(value);
            true
        });
        let tools = &fixture.bench.tools;
        let dialog = pick_resource(tools, &fixture.library, Vec2::splat(10.0), &now, pick);
        assert!(of::<Dialog>(&dialog).show(fixture.ui.root()));
        fixture.ui.settle();
        dialog
    };
    let selected = |dialog: &UIElement| {
        let container = dialog.select("resource-container").remove(0);
        shown(&of::<ResourcePanel>(&container).panel().unwrap()).1
    };
    // What there is now is selected, by its name or by what it is.
    let dialog = open(json!("built-in(built-in:missing)"));
    assert_eq!(selected(&dialog), "missing");
    of::<Dialog>(&dialog).close();
    let dialog = open(json!("empty"));
    assert_eq!(
        (selected(&dialog).as_str(), picked.take().len()),
        ("empty", 0)
    );
    let search = dialog.select("search-component").remove(0);
    let search = of::<Selector>(&search);
    assert_eq!(search.value(), json!("built-in(built-in:empty)"));

    // It is searched for, on another thread.
    search.show();
    let field = search.search.as_ref().unwrap().field.clone();
    of::<TextField>(&field).set_value("MISS".to_owned(), true);
    let start = Instant::now();
    while search.candidates().is_empty() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(1));
        fixture.ui.tick();
    }
    assert_eq!(
        search.candidates()[..],
        [json!("built-in(built-in:missing)")]
    );
    search.set_value(json!("built-in(built-in:missing)"), true);
    assert_eq!(selected(&dialog), "missing");
    let missing = json!("sprite(minecraft:missingno)");
    assert_eq!(picked.take(), [missing]);
    search.hide();
    let cancel = dialog.select(".__cancel-button__").remove(0);
    press(&fixture.ui, &cancel, 0);
    assert_eq!(picked.take(), [json!("empty")], "as it was");
    assert_eq!(dialog.parent(), None);
}
