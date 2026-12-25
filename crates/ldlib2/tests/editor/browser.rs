//! `AssetBrowserGlobalSearchScenario`, `AssetBrowserLiteralNamesScenario`, `AssetBrowserPackedScenario`,
//! `AssetBrowserRevealScenario`, `AssetBrowserUnownedEditScenario` and `ResourceEditorReopenScenario` — the
//! asset browser in an editor, with a mouse.
//!
//! `setRoot` points Java's browser at the folder of a test. One here is made for it.

use std::fs;
use std::rc::Rc;

use ldlib2::configurator::core::ConfiguratorGroup;
use ldlib2::editor::browser::AssetFilter;
use ldlib2::gui::ui::elements::edit::keys;
use ldlib2::gui::ui::elements::inspector::Inspector;
use ldlib2::gui::ui::elements::tree_list::TreeList;
use ldlib2::gui::ui::util::{FileNode, ITreeNode};
use ldlib2::gui::ui::widget::UIElement;
use ldlib2::uitest::TestContext;
use serde_json::json;

use crate::desk::{Desk, check_names, leaves, of, pick, scenario, wait_for_thread};
use crate::folders::{Folders, path_of, write, write_color};

/// The texts of the elements of a class, in the order of the elements.
fn said(t: &TestContext, class: &str) -> Vec<String> {
    let found = t.ui().map(|ui| ui.select(class)).unwrap_or_default();
    found.iter().map(|own| t.stage.text(own)).collect()
}

fn translate(t: &TestContext, entries: &[(&str, &str)]) {
    let mut language = (**t.game.language.borrow()).clone();
    let entries = entries
        .iter()
        .map(|(key, text)| ((*key).to_owned(), (*text).to_owned()));
    language.append(entries);
    t.game.language.replace(Rc::new(language));
}

const STATUS: &str = ".__asset-browser_search-status__";

/// `AssetBrowserGlobalSearchScenario`.
#[test]
fn asset_browser_global_search() {
    scenario("asset_browser_global_search", |t| {
        let folders = Folders::new();
        let root = folders.game().join("global-search");
        for path in [
            "blocks/stone/needle_deep.txt",
            "items/needle_item.txt",
            "haystack.txt",
        ] {
            write(&root.join(path), path);
        }
        fs::create_dir_all(root.join("blocks").join("needle_folder")).unwrap();
        translate(t, &[("editor.assets.search_done", "%s: %s found")]);
        let desk = Desk::new(&t.stage.tools, folders, "global-search");
        let browser = desk.browser();
        browser.field.set_id("asset_search");
        browser.set_filter(AssetFilter {
            shows_all: true,
            ..browser.filter()
        });
        desk.open(t)?;
        t.check(
            "a fresh browser searches the open folder only",
            !browser.is_global(),
        );
        check_names(
            t,
            "the root is listed",
            &["blocks", "items", "haystack.txt"],
            &names(&desk),
        );

        // The folder search does not look into folders.
        t.type_into("#asset_search", "needle")?;
        check_names(
            t,
            "only what is in the open folder",
            &["blocks", "items"],
            &names(&desk),
        );
        t.check_count(STATUS, 0);

        // Switching the scope finds matches anywhere under the root.
        let scope = button(t, "editor.assets.search_scope");
        t.click(&scope)?;
        t.check("the scope is global now", browser.is_global());
        let done = |count: usize| format!("global-search: {count} found");
        let is_done = |t: &TestContext, count| said(t, STATUS) == [done(count)];
        wait_for_thread(t, "the search has finished", |t| is_done(t, 3))?;
        let found = vec!["needle_folder", "needle_deep.txt", "needle_item.txt"];
        check_names(t, "folders first, then by name", &found, &names(&desk));
        t.check_count(".__asset-browser_breadcrumb-segment__", 0);

        // The results follow the sort.
        browser.set_filter(AssetFilter {
            is_ascending: false,
            ..browser.filter()
        });
        let turned = vec!["needle_folder", "needle_item.txt", "needle_deep.txt"];
        wait_for_thread(t, "they are sorted again", |_| names(&desk) == turned)?;
        browser.set_filter(AssetFilter {
            is_ascending: true,
            ..browser.filter()
        });
        wait_for_thread(t, "they are back in order", |_| names(&desk) == found)?;

        // Clearing the search goes to the picked result.
        let (deep, stone) = (
            root.join("blocks/stone/needle_deep.txt"),
            root.join("blocks/stone"),
        );
        let (deep, stone) = (normal(&deep), normal(&stone));
        let cell = desk.cell(&deep).expect("the deep result is on show");
        t.click(&cell)?;
        t.check_equals(
            "the result is selected",
            vec![deep.clone()],
            browser.selected(),
        );
        browser.set_query("");
        t.frames(5)?;
        t.check_equals(
            "it is in the result's folder",
            stone.clone(),
            browser.folder(),
        );
        check_names(
            t,
            "what is in it is on show",
            &["needle_deep.txt"],
            &names(&desk),
        );
        t.check_equals(
            "the result is still selected",
            vec![deep],
            browser.selected(),
        );
        let tree = of::<TreeList<FileNode>>(&browser.tree).selected();
        let tree: Vec<_> = tree.iter().map(|node| node.key().clone()).collect();
        t.check_equals("the tree has followed", vec![stone], tree);
        t.check_count(STATUS, 0);
        t.check("the scope stays for the next search", browser.is_global());

        // Double clicking a folder result opens it.
        t.type_into("#asset_search", "needle_f")?;
        wait_for_thread(t, "the folder is the only result", |t| {
            is_done(t, 1) && names(&desk) == ["needle_folder"]
        })?;
        let folder = normal(&root.join("blocks").join("needle_folder"));
        let cell = desk.cell(&folder).expect("the folder is on show");
        t.double_click(&cell)?;
        t.check_equals("the folder is open", folder, browser.folder());
        t.check_value("#asset_search", "");
        t.check("the grid is a folder again", !browser.is_searching());
        Ok(())
    });
}

fn names(desk: &Desk) -> Vec<String> {
    desk.labels()
}

/// In the spelling of the system, as the browser has it.
fn normal(file: &std::path::Path) -> std::path::PathBuf {
    file.components().collect()
}

/// The tool of the browser that says this when the pointer is on it.
#[track_caller]
fn button(t: &TestContext, tip: &str) -> UIElement {
    let tools = t.ui().unwrap().select(".__resource-toolbar_button__");
    let has_tip = |tool: &UIElement| tool.style().tooltips().iter().any(|own| own == tip);
    tools.into_iter().find(has_tip).expect("such a tool")
}

/// `AssetBrowserLiteralNamesScenario` — names are shown as they are on the disk, also when they happen to be
/// translation keys, or to have a `%` in them.
#[test]
fn asset_browser_literal_names() {
    scenario("asset_browser_literal_names", |t| {
        let names = ["50%_off", "gui.done", "menu.options"];
        let folders = Folders::new();
        for name in names {
            fs::create_dir_all(folders.game().join("literal-names").join(name)).unwrap();
        }
        translate(t, &[("gui.done", "Done"), ("menu.options", "Options...")]);
        let desk = Desk::new(&t.stage.tools, folders, "literal-names");
        desk.open(t)?;
        t.check_count(".__asset-browser_entry-directory__", names.len());
        let tree = of::<TreeList<FileNode>>(&desk.browser().tree);
        tree.set_expanded(&tree.root().unwrap(), true);
        t.frames(3)?;
        let cells = said(t, ".__resource-cell_label__");
        check_names(t, "the grid shows the names", &names, &cells);
        let rows = said(t, ".__asset-browser_tree-node__ text");
        check_names(
            t,
            "and so does the tree, under the root",
            &names,
            &rows[1..],
        );

        // And the way there, which is a button for each folder. In Java that is not looked at.
        for name in names {
            let folder = desk.folders.game().join("literal-names").join(name);
            t.require("the folder opens", desk.browser().open(&folder))?;
            t.frames(2)?;
            let way = said(t, ".__asset-browser_breadcrumb-segment__");
            check_names(t, "the way there", &["literal-names", name], &way);
        }
        Ok(())
    });
}

const LOCK: &str = ".__resource-cell_read-only__";

/// `AssetBrowserPackedScenario` — what a mod ships is read-only and can be overridden; an override that moves
/// away shows the mod's again, and coming back it is over the mod's, not beside it under a new name.
#[test]
fn asset_browser_packed() {
    scenario("asset_browser_packed", |t| {
        let folders = Folders::new();
        let shader = "shaders/compass_node.fsh";
        write(
            &folders.shipped(&format!("ldlib2/{shader}")),
            "void main() {}",
        );
        write_color(
            &folders.shipped("ldlib2/resources/examples/button.color.json"),
            5,
        );
        let files = folders.with_mod(folders.mounts(), &[".color.json"]);
        let desk = Desk::over(&t.stage.tools, folders, files, "ldlib2/assets/ldlib2");
        let browser = desk.browser();
        desk.open(t)?;
        desk.load_project(None);
        browser.set_filter(AssetFilter {
            shows_all: true,
            ..browser.filter()
        });

        let own = |path: &str| desk.folders.asset(&format!("ldlib2/{path}"));
        let (folder, file) = (own("shaders"), own(shader));
        t.require("the shaders are listed", browser.open(&folder))?;
        t.frames(3)?;
        let is_locked = |file: &std::path::Path| {
            desk.cell(file)
                .is_some_and(|cell| !cell.select(LOCK).is_empty())
        };
        t.check("it is marked read-only", is_locked(&file));
        t.right_click(&desk.cell(&file).unwrap())?;
        let offered = |t: &TestContext, name: &str| leaves(t, name).len();
        t.check_equals("it can be copied", 1, offered(t, "menu.copy"));
        for name in ["menu.rename", "assets.cut", "menu.remove"] {
            t.check_equals(name, 0, offered(t, name));
        }
        pick(t, "assets.override")?;
        t.check("the override is in the game folder", file.is_file());
        let shipped = desk.folders.shipped(&format!("ldlib2/{shader}"));
        t.check_equals(
            "with the mod's file in it",
            fs::read(shipped).unwrap(),
            fs::read(&file).unwrap(),
        );

        // Dragged into a folder, it lets the mod's show again.
        let moved = own("shaders/moved/compass_node.fsh");
        fs::create_dir_all(moved.parent().unwrap()).unwrap();
        browser.refresh();
        t.frames(3)?;
        t.check("the override is not read-only", !is_locked(&file));
        let target = desk
            .cell(moved.parent().unwrap())
            .expect("the folder is listed");
        t.drag(&desk.cell(&file).unwrap(), &target)?;
        t.check(
            "it moved into the folder",
            moved.is_file() && !file.exists(),
        );
        t.check("the mod's shows where it was", desk.files.is_packed(&file));
        t.check("the move is undone", desk.history().undo());
        t.check("the override is back", file.is_file() && !moved.exists());
        let on_disk = |folder: &std::path::Path| {
            let entries = fs::read_dir(folder).unwrap();
            let mut names: Vec<_> = entries.map(|own| own.unwrap().file_name()).collect();
            names.sort();
            names
        };
        check_names(
            t,
            "over the mod's",
            &["compass_node.fsh", "moved"],
            &text(on_disk(&folder)),
        );

        // A resource is renamed through its panel, and that is taken back the same way.
        let (examples, red) = (
            own("resources/examples"),
            own("resources/examples/button.color.json"),
        );
        t.require("the examples are listed", browser.open(&examples))?;
        t.frames(3)?;
        t.check("they are marked read-only", is_locked(&red));
        t.right_click(&desk.cell(&red).unwrap())?;
        pick(t, "assets.override")?;
        t.frames(3)?;
        t.check("it is overridden", red.is_file() && !is_locked(&red));
        t.right_click(&desk.cell(&red).unwrap())?;
        pick(t, "menu.rename")?;
        t.check_count(".__resource-rename-field__", 1);
        t.type_into(".__resource-rename-field__", "renamed")?;
        t.key(keys::ENTER, Default::default())?;
        let renamed = own("resources/examples/renamed.color.json");
        t.check("it is renamed", renamed.is_file());
        t.check("the mod's shows where it was", desk.files.is_packed(&red));
        t.check("the renaming is undone", desk.history().undo());
        check_names(
            t,
            "over the mod's",
            &["button.color.json"],
            &text(on_disk(&examples)),
        );
        Ok(())
    });
}

fn text(names: Vec<std::ffi::OsString>) -> Vec<String> {
    names
        .into_iter()
        .map(|name| name.into_string().unwrap())
        .collect()
}

/// `AssetBrowserRevealScenario` — a file is revealed however its path is spelled, and the root's as well.
#[test]
fn asset_browser_reveal() {
    scenario("asset_browser_reveal", |t| {
        let folders = Folders::new();
        fs::create_dir_all(folders.game().join("reveal/a/b/c")).unwrap();
        let desk = Desk::new(&t.stage.tools, folders, "./other/../reveal");
        let browser = desk.browser();
        desk.open(t)?;
        let root = desk.folders.game().join("reveal");
        t.require("it is there", browser.reveal(&root.join("./a/../a/b")))?;
        t.frames(3)?;
        t.check_equals("the folder it is in", root.join("a"), browser.folder());
        let way = said(t, ".__asset-browser_breadcrumb-segment__");
        check_names(
            t,
            "the way there begins at the root",
            &["reveal", "a"],
            &way,
        );
        let tree = of::<TreeList<FileNode>>(&browser.tree).selected();
        t.check(
            "the tree follows it",
            tree.iter().any(|node| *node.key() == root.join("a")),
        );
        t.check_equals(
            "it is selected",
            vec![root.join("a").join("b")],
            browser.selected(),
        );
        Ok(())
    });
}

/// `AssetBrowserUnownedEditScenario` — a resource in a folder no provider covers is one value while the browser
/// has the folder open: what is edited is what a reference to the file reads, and a save is not read again.
/// Java's graph, saved from the library of another editor, is that library's `set`.
#[test]
fn asset_browser_unowned_edit() {
    scenario("asset_browser_unowned_edit", |t| {
        let folders = Folders::new();
        let file = folders
            .game()
            .join("ldlib2/unowned/textures/edited.texture.json");
        let graph = folders
            .game()
            .join("ldlib2/unowned/graphs/sub.test_graph.json");
        write(&file, r##"{ "type": "texture", "data": "#ffff0000" }"##);
        write(
            &graph,
            r#"{ "type": "test_graph", "data": { "nodes": [] } }"#,
        );
        let desk = Desk::new(&t.stage.tools, folders, "ldlib2");
        desk.open(t)?;
        desk.load_project(None);
        let textures = desk.library("texture");
        let path = path_of(&desk.files, &file);
        t.check(
            "no provider has it",
            textures.entries().iter().all(|own| own.path != path),
        );
        t.require("a reference is resolved", textures.get(&path).is_some())?;

        let browser = desk.browser();
        t.require("its folder opens", browser.open(file.parent().unwrap()))?;
        t.frames(5)?;
        browser.activate(&file);
        t.frames(5)?;
        let inspector = of::<Inspector>(&desk.editor().inspector);
        t.require("the inspector shows it", inspector.inspected().is_some())?;
        let mut rows = ConfiguratorGroup::default();
        inspector.inspected().unwrap().build_configurator(&mut rows);
        let row = rows.configurators[0].as_value().unwrap();
        let edit = row.edit(json!("#ff0000ff")).expect("another colour");
        t.check("it is changed", edit.execute());
        let read = |file| {
            let text = fs::read_to_string(file).unwrap();
            serde_json::from_str::<serde_json::Value>(&text).unwrap()["data"].clone()
        };
        t.check_equals("the file has the edit", json!("#ff0000ff"), read(&file));
        let after = textures.get(&path).unwrap();
        t.check_equals(
            "and so has a reference",
            json!("#ff0000ff"),
            (*after).clone(),
        );
        textures.refresh();
        t.frames(20)?;
        let again = textures.get(&path).unwrap();
        t.check(
            "a save does not make it read again",
            Rc::ptr_eq(&after, &again),
        );

        let graphs = desk.library("test_graph");
        let path = path_of(&desk.files, &graph);
        let mut edited = (*graphs.get(&path).expect("the graph is resolved")).clone();
        edited["uitest_saved"] = json!(true);
        graphs.set(&path, edited.clone()).unwrap();
        t.check_equals("the graph's file has the save", edited, read(&graph));
        Ok(())
    });
}
