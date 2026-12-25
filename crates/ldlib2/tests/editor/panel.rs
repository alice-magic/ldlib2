//! `ResourceMultiSelectAndRenameScenario`, `ResourceProviderFromFolderScenario` and
//! `ResourceEditorReopenScenario` — the resources of a kind and the files of a folder, several at a time.

use std::fs;
use std::path::Path;

use glam::Vec2;
use ldlib2::editor::browser::AssetFilter;
use ldlib2::editor::resource::{ProviderPanel, ResourcePanel, SortMode};
use ldlib2::gui::ui::elements::edit::keys;
use ldlib2::gui::ui::elements::text::TextElement;
use ldlib2::gui::ui::widget::{Modifiers, UIElement};
use ldlib2::uitest::{InputEvent, TestContext};
use serde_json::json;

use crate::desk::{Desk, Done, check_names, leaves, of, pick, scenario};
use crate::folders::{Folders, write, write_color};

const LEFT_CTRL: i32 = 341;
const LEFT_SHIFT: i32 = 340;
const F2: i32 = 291;
const NONE: Modifiers = Modifiers {
    shift: false,
    ctrl: false,
    alt: false,
};
const FIELD: &str = ".__resource-rename-field__";
const MARQUEE: &str = ".__resource-drag-selection__";

/// The cells in there that can be seen, with what they say.
fn cells(t: &TestContext, parent: &UIElement) -> Vec<(String, UIElement)> {
    let labels = parent.select(".__resource-cell_label__").into_iter();
    let shown = labels.filter(|label| label.parent().is_some_and(|cell| cell.is_displayed()));
    shown
        .map(|label| (t.stage.text(&label), label.parent().unwrap()))
        .collect()
}

fn names(t: &TestContext, parent: &UIElement) -> Vec<String> {
    cells(t, parent).into_iter().map(|(name, _)| name).collect()
}

#[track_caller]
fn cell(t: &TestContext, parent: &UIElement, name: &str) -> UIElement {
    let found = cells(t, parent).into_iter().find(|(own, _)| own == name);
    found.unwrap_or_else(|| panic!("no cell {name}")).1
}

fn click_with(t: &mut TestContext, key: i32, target: &UIElement) -> Done {
    t.key_down(key)?;
    t.click(target)?;
    t.key_up(key)
}

/// `dragMarquee` — from below the second to the corner of the first.
fn draw_marquee(t: &mut TestContext, from: &UIElement, to: &UIElement) -> Done {
    let start = to.position() + to.size() + Vec2::new(4.0, 18.0);
    let end = from.position() + 2.0;
    for event in [
        InputEvent::Move(start),
        InputEvent::Press(0),
        InputEvent::Move(end),
    ] {
        t.deliver(event)?;
        t.frame()?;
    }
    t.frames(2)?;
    let drawn = t.el(MARQUEE)?;
    let far = drawn.position() + drawn.size();
    let is_near = |a: Vec2, b: Vec2| (a - b).abs().max_element() < 0.5;
    let covers = is_near(drawn.position(), start.min(end)) && is_near(far, start.max(end));
    t.check("the rectangle is what was dragged over", covers);
    t.deliver(InputEvent::Release(0))?;
    t.frames(2)?;
    t.check_count(MARQUEE, 0);
    Ok(())
}

/// A point of a grid where nothing is.
fn nowhere(grid: &UIElement) -> Vec2 {
    let port = grid
        .select("scroller-view")
        .into_iter()
        .next()
        .expect("it scrolls");
    port.position() + port.size() - 25.0
}

/// `ResourceMultiSelectAndRenameScenario`, the first part: a panel of resources.
#[test]
fn resource_multiselect_and_rename() {
    scenario("resource_multiselect_and_rename", |t| {
        let folders = Folders::new();
        let folder = folders.game().join("res-multiselect");
        for (name, color) in [("alpha", 1), ("beta", 2), ("gamma", 3), ("delta", 4)] {
            write_color(&folder.join(format!("{name}.color.json")), color);
        }
        let desk = Desk::new(&t.stage.tools, folders, "ldlib2");
        desk.open(t)?;
        desk.load_project(None);
        let library = desk.library("color");
        let provider = library.add_folder(&folder).unwrap().unwrap();
        let mut view = library.view();
        (view.is_list, view.cell_width, view.sort) = (false, 15, SortMode::Name);
        library.set_view(view);
        t.require("its tab is there", desk.strip().select("color"))?;
        let kinds = desk.element.select("resource-container");
        let own = kinds
            .iter()
            .find(|own| of::<ResourcePanel>(own).library.kind.name == "color");
        let own = of::<ResourcePanel>(own.expect("the colours"));
        own.reload();
        own.select(Some(&provider));
        t.frames(3)?;
        let element = own.panel().expect("its panel");
        let panel = of::<ProviderPanel>(&element);
        let all = ["alpha", "beta", "delta", "gamma"];
        check_names(t, "four colours", &all, &names(t, &element));
        let selected = || {
            let paths = panel.selected();
            paths
                .iter()
                .map(|path| provider.name_of(path).to_owned())
                .collect::<Vec<_>>()
        };

        // Larger cells are the same cells.
        let before: Vec<_> = cells(t, &element);
        view.cell_width = 40;
        library.set_view(view);
        t.frames(5)?;
        let wide = cells(t, &element);
        t.check(
            "they are 40 wide",
            wide.iter().all(|(_, cell)| cell.size().x == 40.0),
        );
        t.check("and the same", wide == before);
        view.cell_width = 15;
        library.set_view(view);
        t.frames(5)?;
        t.check(
            "15 again",
            before.iter().all(|(_, cell)| cell.size().x == 15.0),
        );

        // One, none, several, and a range.
        t.click(&cell(t, &element, "alpha"))?;
        check_names(t, "one", &["alpha"], &selected());
        t.click(nowhere(&element))?;
        check_names(t, "none", &[], &selected());
        t.click(&cell(t, &element, "alpha"))?;
        click_with(t, LEFT_CTRL, &cell(t, &element, "gamma"))?;
        check_names(t, "another as well", &["alpha", "gamma"], &selected());
        let said = element.flatten().iter().any(|own| {
            own.widget::<TextElement>().is_some() && t.stage.text(own).contains("selected_count")
        });
        t.check("the bar says how many", said);
        click_with(t, LEFT_CTRL, &cell(t, &element, "alpha"))?;
        check_names(t, "but for the first", &["gamma"], &selected());
        t.click(&cell(t, &element, "beta"))?;
        click_with(t, LEFT_SHIFT, &cell(t, &element, "gamma"))?;
        check_names(
            t,
            "a range",
            &["beta", "delta", "gamma"],
            &sorted(selected()),
        );
        t.click(&cell(t, &element, "delta"))?;
        click_with(t, LEFT_SHIFT, &cell(t, &element, "alpha"))?;
        check_names(
            t,
            "backwards",
            &["alpha", "beta", "delta"],
            &sorted(selected()),
        );

        t.click(nowhere(&element))?;
        draw_marquee(t, &cell(t, &element, "alpha"), &cell(t, &element, "beta"))?;
        check_names(t, "a rectangle", &["alpha", "beta"], &sorted(selected()));

        // Copied, and taken back.
        t.right_click(&cell(t, &element, "alpha"))?;
        check_names(
            t,
            "they are still selected",
            &["alpha", "beta"],
            &sorted(selected()),
        );
        pick(t, "menu.copy")?;
        t.check_count(".__confirm-button__", 1);
        t.click(".__confirm-button__")?;
        t.frames(10)?;
        t.check_equals("two more", 6, names(t, &element).len());
        t.check("it is taken back", desk.history().undo());
        t.frames(10)?;
        check_names(t, "four again", &all, &names(t, &element));

        // Removed, and taken back.
        t.click(&cell(t, &element, "gamma"))?;
        click_with(t, LEFT_CTRL, &cell(t, &element, "delta"))?;
        t.right_click(&cell(t, &element, "gamma"))?;
        pick(t, "menu.remove")?;
        t.click(".__confirm-button__")?;
        t.frames(10)?;
        check_names(t, "two are left", &["alpha", "beta"], &names(t, &element));
        t.check("it is taken back", desk.history().undo());
        t.frames(10)?;
        check_names(t, "four again", &all, &names(t, &element));

        // A name is changed in a field that is wider than the cell, or not after all.
        t.click(&cell(t, &element, "alpha"))?;
        let focused = t.require_ui()?.focused();
        t.key(F2, NONE)?;
        t.check_bounds(FIELD, |area| area.size().x >= 89.5);
        t.check(
            "the cell is as narrow as it was",
            before[0].1.size().x <= 20.0,
        );
        t.type_into(FIELD, "should_not_commit")?;
        t.key(keys::ESCAPE, NONE)?;
        t.check_count(FIELD, 0);
        check_names(t, "nothing has another name", &all, &names(t, &element));
        t.check(
            "the grid has the keys again",
            t.require_ui()?.focused() == focused,
        );
        t.key(F2, NONE)?;
        t.type_into(FIELD, "alpha_renamed")?;
        t.key(keys::ENTER, NONE)?;
        t.check_count(FIELD, 0);
        t.frames(10)?;
        let renamed = cell(t, &element, "alpha_renamed");
        t.check("it has, and is as narrow", renamed.size().x <= 20.0);
        t.check(
            "and again the grid has the keys",
            t.require_ui()?.focused() == focused,
        );
        Ok(())
    });
}

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names
}

/// `ResourceMultiSelectAndRenameScenario`, the second part: the asset browser.
#[test]
fn asset_browser_multiselect_and_rename() {
    scenario("asset_browser_multiselect_and_rename", |t| {
        let folders = Folders::new();
        let root = folders.game().join("asset-multiselect");
        fs::create_dir_all(root.join("sub")).unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            write(&root.join(name), name);
        }
        for name in ["beta", "delta"] {
            write_color(&root.join("colors").join(format!("{name}.color.json")), 7);
        }
        let desk = Desk::new(&t.stage.tools, folders, "asset-multiselect");
        desk.open(t)?;
        desk.load_project(None);
        let browser = desk.browser();
        browser.set_filter(AssetFilter {
            shows_all: true,
            ..browser.filter()
        });
        browser.set_look((false, 15));
        t.frames(3)?;
        let grid = &browser.grid;
        let at = |name: &str| root.join(name);
        let found = |name: &str| desk.cell(&at(name)).expect("such a file");
        let selected = || sorted(base_names(&browser.selected()));
        check_names(
            t,
            "all of it",
            &["colors", "sub", "a.txt", "b.txt", "c.txt"],
            &desk.labels(),
        );

        t.click(&found("a.txt"))?;
        check_names(t, "one", &["a.txt"], &selected());
        t.click(nowhere(grid))?;
        check_names(t, "none", &[], &selected());
        t.click(&found("a.txt"))?;
        click_with(t, LEFT_CTRL, &found("c.txt"))?;
        check_names(t, "two", &["a.txt", "c.txt"], &selected());
        click_with(t, LEFT_SHIFT, &found("b.txt"))?;
        check_names(t, "from the last to this", &["b.txt", "c.txt"], &selected());
        t.click(nowhere(grid))?;
        draw_marquee(t, &found("a.txt"), &found("b.txt"))?;
        check_names(t, "a rectangle", &["a.txt", "b.txt"], &selected());

        // Copied into another folder, and deleted there.
        t.right_click(&found("a.txt"))?;
        pick(t, "menu.copy")?;
        t.require("the folder opens", browser.open(&at("sub")))?;
        t.frames(3)?;
        t.check("it is empty", desk.labels().is_empty());
        t.right_click(nowhere(grid))?;
        pick(t, "assets.paste")?;
        check_names(t, "they are pasted", &["a.txt", "b.txt"], &desk.labels());
        t.click(&found("sub/a.txt"))?;
        t.key(i32::from(b'A'), Modifiers { ctrl: true, ..NONE })?;
        check_names(t, "both are selected", &["a.txt", "b.txt"], &selected());
        t.right_click(&found("sub/a.txt"))?;
        pick(t, "menu.remove")?;
        t.click(".__confirm-button__")?;
        t.frames(5)?;
        t.check("it is empty again", desk.labels().is_empty());

        // Moved there by a drag.
        t.require("back it goes", browser.open(&root))?;
        t.frames(3)?;
        t.click(&found("a.txt"))?;
        click_with(t, LEFT_CTRL, &found("b.txt"))?;
        t.drag(&found("a.txt"), &found("sub"))?;
        let moved = ["sub/a.txt", "sub/b.txt"]
            .iter()
            .all(|name| at(name).is_file());
        t.check("both moved", moved && !at("a.txt").exists());
        check_names(
            t,
            "and are gone from here",
            &["colors", "sub", "c.txt"],
            &desk.labels(),
        );

        t.right_click(&found("c.txt"))?;
        pick(t, "menu.rename")?;
        t.check_bounds(FIELD, |area| area.size().x >= 89.5);
        t.type_into(FIELD, "c_renamed.txt")?;
        t.key(keys::ENTER, NONE)?;
        t.check("it has another name", at("c_renamed.txt").is_file());
        check_names(
            t,
            "here as well",
            &["colors", "sub", "c_renamed.txt"],
            &desk.labels(),
        );

        // Resources go through their panel, so that they come back.
        t.require("the colours", browser.open(&at("colors")))?;
        t.frames(3)?;
        t.click(&found("colors/beta.color.json"))?;
        click_with(t, LEFT_CTRL, &found("colors/delta.color.json"))?;
        t.key(keys::DELETE, NONE)?;
        t.click(".__confirm-button__")?;
        let are_there = || fs::read_dir(at("colors")).unwrap().count();
        t.check_equals("both are gone", 0, are_there());
        t.check("it is taken back", desk.history().undo());
        t.check_equals("both are back", 2, are_there());
        Ok(())
    });
}

fn base_names(files: &[std::path::PathBuf]) -> Vec<String> {
    let name = |file: &std::path::PathBuf| file.file_name().unwrap().to_string_lossy().into_owned();
    files.iter().map(name).collect()
}

/// `ResourceProviderFromFolderScenario` — a folder becomes a provider by its menu, once; and what a panel shows
/// is sorted, searched, and never hides what was just made.
#[test]
fn resource_provider_from_folder() {
    scenario("resource_provider_from_folder", |t| {
        let folders = Folders::new();
        let folder = folders.game().join("provider-folder").join("textures_src");
        fs::create_dir_all(&folder).unwrap();
        let desk = Desk::new(&t.stage.tools, folders, "provider-folder");
        desk.open(t)?;
        desk.load_project(None);
        t.frames(3)?;
        let textures = desk.library("texture");
        t.require(
            "it is no provider yet",
            textures.provider_of(&folder).is_none(),
        )?;
        let offered = |t: &mut TestContext| -> Result<usize, ldlib2::uitest::Failure> {
            t.right_click(&desk.cell(&folder).expect("the folder"))?;
            let branch = branch(t, "assets.add_provider");
            t.hover(&branch.expect("a branch for the kinds"))?;
            t.frames(20)?;
            Ok(leaves(t, "texture").len())
        };
        let count = offered(t)?;
        t.check_equals("textures are offered", 1, count);
        pick(t, "texture")?;
        let provider = textures.provider_of(&folder);
        let provider = provider.ok_or_else(|| ldlib2::uitest::Failure::new("It is no provider"))?;
        t.check(
            "the user's own, which is saved",
            textures.is_custom(&provider),
        );
        t.key(keys::ESCAPE, NONE)?;
        t.click(nowhere(&desk.browser().grid))?;
        let count = offered(t)?;
        t.check_equals("and once is enough", 0, count);
        t.click(nowhere(&desk.browser().grid))?;

        for name in ["b_red", "a_green", "c_blue"] {
            provider
                .set(&provider.path_for(name).unwrap(), json!("#ffff0000"))
                .unwrap();
        }
        t.require("its tab is there", desk.strip().select("texture"))?;
        let kinds = desk.element.select("resource-container");
        let own = kinds
            .iter()
            .find(|own| of::<ResourcePanel>(own).library.kind.name == "texture");
        let own = of::<ResourcePanel>(own.expect("the textures"));
        own.reload();
        own.select(Some(&provider));
        t.frames(3)?;
        let element = own.panel().unwrap();
        let panel = of::<ProviderPanel>(&element);
        t.check_equals("three of them", 3, names(t, &element).len());
        let tool = |tip: &str| {
            let tools = panel.toolbar.children().into_iter();
            let mut tools = tools.filter(|own| own.style().tooltips().iter().any(|own| own == tip));
            tools.next().expect("such a tool")
        };
        t.click(&tool("editor.assets.sort"))?;
        pick(t, "resource.sort_name")?;
        t.frames(3)?;
        check_names(
            t,
            "by name",
            &["a_green", "b_red", "c_blue"],
            &names(t, &element),
        );
        t.check_equals("for all of the kind", SortMode::Name, textures.view().sort);
        let mut view = textures.view();
        view.is_ascending = false;
        textures.set_view(view);
        t.frames(5)?;
        check_names(
            t,
            "the other way",
            &["c_blue", "b_red", "a_green"],
            &names(t, &element),
        );

        panel.field.set_id("resource_search");
        t.type_into("#resource_search", "red")?;
        t.frames(5)?;
        check_names(t, "what is searched", &["b_red"], &names(t, &element));
        t.check_equals(
            "the others are hidden, not gone",
            3,
            element.select(".__resource-cell_label__").len(),
        );
        let other = textures.providers().into_iter().next().unwrap();
        own.select(Some(&other));
        own.select(Some(&provider));
        t.frames(3)?;
        let element = own.panel().unwrap();
        let panel = of::<ProviderPanel>(&element);
        t.check_equals("the search came along", "red", &*panel.search_text());
        check_names(t, "and still searches", &["b_red"], &names(t, &element));

        // Something new is to be seen.
        t.right_click(nowhere(&element))?;
        let new = branch(t, "menu.new").or_else(|| branch(t, "menu.add_resource"));
        if let Some(new) = new {
            t.hover(&new)?;
            t.frames(20)?;
        }
        pick(t, "color_rect_texture")?;
        t.frames(5)?;
        t.check_equals("the search is over", "", &*panel.search_text());
        t.check_equals("all of them", 4, names(t, &element).len());
        check_names(
            t,
            "where it belongs",
            &["new_res", "c_blue", "b_red", "a_green"],
            &names(t, &element),
        );

        // A name that would be in another folder is none.
        let green = provider.path_for("a_green").unwrap();
        t.check(
            "it is refused",
            panel.actions.rename(&green, "sub/a_green").is_none(),
        );
        t.check(
            "and it is still there",
            provider.has(&green) && file_is(&folder, "a_green"),
        );
        Ok(())
    });
}

fn file_is(folder: &Path, name: &str) -> bool {
    folder.join(format!("{name}.texture.json")).is_file()
}

/// The row of a branch of the open menus.
fn branch(t: &TestContext, name: &str) -> Option<UIElement> {
    use ldlib2::gui::ui::elements::menu::Menu;
    use ldlib2::gui::ui::util::{ITreeNode, MenuKey};
    let menus = t.ui()?.select("menu");
    let mut rows = menus.iter().flat_map(|menu| of::<Menu>(menu).entries());
    let found = rows.find(|(node, _)| {
        let key = matches!(node.key(), MenuKey::Entry { name: own, .. } if own.ends_with(name));
        key && !node.is_leaf()
    });
    found.map(|(_, row)| row)
}

/// `ResourceEditorReopenScenario` — what is opened is in front, and opened again it is not there twice. The
/// second half is for whoever opens the views: see `ResourceHost::open_view`. What is this crate's is that both
/// the panel and the browser ask for the same resource.
#[test]
fn resource_editor_reopen() {
    scenario("resource_editor_reopen", |t| {
        let folders = Folders::new();
        let file = folders.game().join("ldlib2").join("reopen.test_graph.json");
        write(&file, r#"{ "type": "test_graph", "data": {} }"#);
        let desk = Desk::new(&t.stage.tools, folders, "ldlib2");
        desk.open(t)?;
        desk.load_project(None);
        let editor = desk.editor();
        let graphs = desk.library("test_graph");
        let provider = graphs.add_folder(file.parent().unwrap()).unwrap().unwrap();
        let path = provider.path_for("reopen").unwrap();
        let kinds = desk.element.select("resource-container");
        let own = kinds
            .iter()
            .find(|own| of::<ResourcePanel>(own).library.kind.name == "test_graph");
        let own = of::<ResourcePanel>(own.expect("the graphs"));
        own.reload();
        own.select(Some(&provider));
        let element = own.panel().unwrap();
        t.check(
            "the panel opens it",
            of::<ProviderPanel>(&element).actions.open(&path),
        );
        t.frames(3)?;
        let view = desk.view("test_graph");
        let is_in_front = || {
            let dock = editor.dock();
            dock.pane_of(view).and_then(|pane| pane.selected()) == Some(view)
        };
        t.check("it is in front of what was there", is_in_front());
        editor.edit_dock(|dock| dock.select(desk.view("Stylesheet Editor")));
        t.check("until another is", !is_in_front());
        desk.browser().activate(&file);
        t.frames(3)?;
        let is_one = |id: &_| {
            editor
                .view(*id)
                .is_some_and(|view| view.name == "test_graph")
        };
        t.check_equals(
            "it is there once",
            1,
            editor.all_views().iter().filter(|id| is_one(id)).count(),
        );
        t.check("and in front again", is_in_front());
        Ok(())
    });
}
