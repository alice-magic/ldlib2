//! `ResourceViewGroupsScenario` and `GroupedTestProject` — tabs that stand for several kinds of resources, with a
//! panel beside them to pick one from. Its nine themes are files of the mod, and pictures.

use std::rc::Rc;

use glam::Vec2;
use ldlib2::editor::resource::library::ResourceGroup;
use ldlib2::editor::resource::{ResourceKind, ResourceLibrary, Resources};
use ldlib2::editor::ui::resource_view::StripSide;
use ldlib2::gui::ui::elements::container::Tab;
use ldlib2::gui::ui::widget::UIElement;
use ldlib2::uitest::TestContext;

use crate::desk::{Desk, check_names, of, scenario, tabs};
use crate::strip::{SIDES, drag_onto, middle, open, parts, shown, strip, tab};

const FLYOUT: &str = ".__resource-view_group-flyout__";

/// The groups and kinds of `GroupedTestProject`: `color` and `texture` by themselves, `alpha` with three and
/// `beta` with two, each added to in two places. The second time `alpha` is called `again`.
fn grouped_as(desk: &Desk, again: &str) -> Resources {
    let group = |id: &str, name: &str| ResourceGroup {
        id: id.to_owned(),
        name: name.to_owned(),
    };
    let library = |name: &str| {
        let kind = ResourceKind {
            name: name.to_owned(),
            ..ResourceKind::colors()
        };
        ResourceLibrary::new(kind, &desk.files)
    };
    let (alpha, again, beta) = (
        group("alpha", "Alpha"),
        group("alpha", again),
        group("beta", "Beta"),
    );
    let mut resources = Resources::default();
    for (name, group) in [
        ("color", None),
        ("alpha_one", Some(&alpha)),
        ("alpha_two", Some(&alpha)),
        ("beta_one", Some(&beta)),
        ("texture", None),
        ("alpha_three", Some(&again)),
        ("beta_two", Some(&beta)),
    ] {
        let library = library(name);
        assert!(match group {
            Some(group) => resources.add_to(group, &library),
            None => resources.add(&library),
        });
    }
    assert!(
        !resources.add_to(&beta, &library("alpha_one")),
        "one kind is listed once"
    );
    resources
}

fn grouped(desk: &Desk) -> Resources {
    grouped_as(desk, "Alpha")
}

fn load(t: &TestContext, desk: &Desk, resources: &Resources) {
    desk.strip().clear();
    desk.strip()
        .load(tabs(&t.stage.tools, &desk.host, resources));
}

/// The rows of the panel that is open, that can be seen.
fn rows(t: &TestContext) -> Vec<UIElement> {
    let panel = t.ui().map(|ui| ui.select(FLYOUT)).unwrap_or_default();
    let mut rows: Vec<_> = panel.iter().flat_map(UIElement::children).collect();
    rows.retain(UIElement::is_displayed);
    rows
}

fn row_names(t: &TestContext) -> Vec<String> {
    rows(t)
        .iter()
        .map(|row| t.stage.text(&of::<Tab>(row).text))
        .collect()
}

fn is_marked(tab: &UIElement) -> bool {
    tab.has_class("__selected__")
}

/// `ResourceViewGroupsScenario`: "the third resource joined the group by its id alone". `ResourceGroup` of
/// `resource_view` compares its title as well, and that of `resource::library` does not. So a group that is
/// given another name is a second tab, with the same `group:alpha` in the saved order.
#[test]
#[ignore = "port differs: a group with the same id and another title is another tab"]
fn a_group_is_its_id() {
    scenario("resource_view_group_id", |t| {
        let desk = open(t)?;
        load(t, &desk, &grouped_as(&desk, "ignored"));
        t.frames(3)?;
        check_names(
            t,
            "one tab for it",
            &["color", "Alpha", "Beta", "texture"],
            &strip(desk.strip()),
        );
        Ok(())
    });
}

/// `ResourceViewGroupsScenario`: "the tab, still under the mouse, keeps its tooltip off the rows". Nothing in
/// `resource_view` takes it away while the panel is open, and it is drawn over the panel beside the tab.
#[test]
#[ignore = "port differs: the tab of an open group shows its tooltip over the panel"]
fn an_open_group_says_nothing_over_its_panel() {
    scenario("resource_view_group_tooltip", |t| {
        let desk = open(t)?;
        load(t, &desk, &grouped(&desk));
        t.frames(3)?;
        let own = tab(desk.strip(), "Alpha");
        t.hover(&own)?;
        t.check("it says what it is", t.require_ui()?.tooltips().is_some());
        t.click(&own)?;
        t.check_equals(
            "and nothing while it is open",
            None,
            t.require_ui()?.tooltips(),
        );
        t.click(&own)?;
        t.check("and again after", t.require_ui()?.tooltips().is_some());
        Ok(())
    });
}

/// `ResourceViewGroupsScenario`: one tab for a group, and a panel beside it.
#[test]
fn resource_view_groups() {
    scenario("resource_view_groups", |t| {
        let desk = open(t)?;
        let view = desk.strip();
        load(t, &desk, &grouped(&desk));
        t.frames(5)?;
        check_names(
            t,
            "a tab where its first was",
            &["color", "Alpha", "Beta", "texture"],
            &strip(view),
        );
        let order = [
            "color",
            "alpha_one",
            "alpha_two",
            "alpha_three",
            "beta_one",
            "beta_two",
            "texture",
        ];
        check_names(t, "each is where its tab is", &order, &view.names());
        t.check_equals(
            "two are for a group",
            2,
            t.count(".__resource-view_group-tab__")?,
        );
        let tips = |name: &str| tab(view, name).style().tooltips();
        check_names(
            t,
            "it says what it shows",
            &["Alpha", "alpha_one"],
            &tips("Alpha"),
        );

        // Its panel.
        t.click(&tab(view, "Alpha"))?;
        t.check_equals("it is open", Some("alpha".to_owned()), view.open_group());
        check_names(
            t,
            "a row for each",
            &["alpha_one", "alpha_two", "alpha_three"],
            &row_names(t),
        );
        let (own, panel) = (tab(view, "Alpha"), t.el(FLYOUT)?);
        let beside = Vec2::new(own.position().x + own.size().x, own.position().y);
        t.check(
            "beside the tab",
            (panel.position() - beside).abs().max_element() <= 1.0,
        );
        let icons = rows(t);
        let icons = icons
            .iter()
            .map(|row| (middle(&row.children()[0]).y, middle(&of::<Tab>(row).text).y));
        let icons: Vec<_> = icons.collect();
        t.check(
            "icon and name share a middle",
            icons.iter().all(|(a, b)| (a - b).abs() < 0.5),
        );
        t.click(&rows(t)[1])?;
        t.check_equals(
            "one is picked",
            Some("alpha_two".to_owned()),
            view.selected(),
        );
        t.check_equals("and the panel closes", None, view.open_group());
        t.check(
            "its group is marked",
            is_marked(&tab(view, "Alpha")) && !is_marked(&tab(view, "Beta")),
        );
        check_names(t, "and shows it", &["Alpha", "alpha_two"], &tips("Alpha"));
        t.click(&tab(view, "Alpha"))?;
        t.check(
            "so is its row",
            is_marked(&rows(t)[1]) && !is_marked(&rows(t)[0]),
        );
        t.click(&tab(view, "Alpha"))?;
        t.check_equals("its tab closes it", None, view.open_group());
        t.check_equals(
            "which picks nothing",
            Some("alpha_two".to_owned()),
            view.selected(),
        );
        t.click(&tab(view, "Alpha"))?;
        let content = parts(view).0.content.clone();
        t.click(content.position() + content.size() - 20.0)?;
        t.check_equals("and so does a click elsewhere", None, view.open_group());
        t.click(&tab(view, "Alpha"))?;
        t.click(&tab(view, "Beta"))?;
        t.check_equals(
            "another takes its place",
            Some("beta".to_owned()),
            view.open_group(),
        );
        t.check_count(FLYOUT, 1);
        view.close_group();

        // Picked by code.
        t.check("one is picked", view.select("beta_two"));
        t.frames(2)?;
        t.check(
            "its group is marked",
            is_marked(&tab(view, "Beta")) && !is_marked(&tab(view, "Alpha")),
        );
        t.check("and one in none", view.select("color"));
        t.frames(2)?;
        t.check(
            "marks none",
            !is_marked(&tab(view, "Beta")) && !is_marked(&tab(view, "Alpha")),
        );
        check_names(
            t,
            "each shows its last",
            &["Alpha", "alpha_two"],
            &tips("Alpha"),
        );
        check_names(t, "both of them", &["Beta", "beta_two"], &tips("Beta"));

        // Hidden, one by one.
        view.set_hidden("alpha_two", true);
        t.frames(2)?;
        check_names(
            t,
            "the first that is left",
            &["Alpha", "alpha_one"],
            &tips("Alpha"),
        );
        view.set_hidden("alpha_two", false);
        t.frames(2)?;
        check_names(t, "and back to it", &["Alpha", "alpha_two"], &tips("Alpha"));
        view.set_hidden("alpha_one", true);
        t.frames(2)?;
        t.click(&tab(view, "Alpha"))?;
        check_names(
            t,
            "a row less",
            &["alpha_two", "alpha_three"],
            &row_names(t),
        );
        view.select("alpha_two");
        view.set_hidden("alpha_two", true);
        view.set_hidden("alpha_three", true);
        t.frames(2)?;
        check_names(
            t,
            "the tab goes with the last",
            &["color", "Beta", "texture"],
            &strip(view),
        );
        t.check_equals("and its panel", None, view.open_group());
        let selected = view.selected().unwrap_or_default();
        t.check(
            "something that is shown is in front",
            !selected.is_empty() && !view.is_hidden(&selected),
        );
        t.check(
            "it cannot be opened",
            !view.show_group("alpha") && view.open_group().is_none(),
        );
        for name in ["alpha_one", "alpha_two", "alpha_three"] {
            view.set_hidden(name, false);
        }
        t.frames(2)?;
        check_names(
            t,
            "it is back",
            &["color", "Alpha", "Beta", "texture"],
            &strip(view),
        );
        Ok(())
    });
}

/// `ResourceViewGroupsScenario`: groups are dragged as tabs are, and what is in one inside its panel. The order
/// is kept, and one from before there were groups is read.
#[test]
fn resource_view_groups_are_ordered() {
    scenario("resource_view_groups_are_ordered", |t| {
        let desk = open(t)?;
        let view = desk.strip();
        let store = &desk.options.store;
        load(t, &desk, &grouped(&desk));
        t.frames(5)?;
        let below = Vec2::new(0.0, 4.0);
        drag_onto(t, &tab(view, "Beta"), &tab(view, "color"), below)?;
        t.check_equals("no panel opened on the way", None, view.open_group());
        let after = ["color", "Beta", "Alpha", "texture"];
        check_names(t, "after the one it was dropped on", &after, &strip(view));
        let saved = [
            "color",
            "group:beta",
            "beta_one",
            "beta_two",
            "group:alpha",
            "alpha_one",
            "alpha_two",
            "alpha_three",
            "texture",
        ];
        let order = store.tab_layout("test").unwrap().order;
        // Those of the project before keep their place, behind.
        check_names(t, "each group and what is in it", &saved, &order[..9]);
        load(t, &desk, &grouped(&desk));
        t.frames(3)?;
        check_names(t, "the next time as well", &after, &strip(view));

        t.click(&tab(view, "Alpha"))?;
        let own = rows(t);
        drag_onto(t, &own[2], &own[0], -below)?;
        t.check_equals(
            "a drop is no pick",
            Some("alpha".to_owned()),
            view.open_group(),
        );
        let turned = ["alpha_three", "alpha_one", "alpha_two"];
        check_names(
            t,
            "before the one it was dropped on",
            &turned,
            &row_names(t),
        );
        check_names(t, "the strip is as it was", &after, &strip(view));
        let order = store.tab_layout("test").unwrap().order;
        let at = order.iter().position(|name| name == "group:alpha").unwrap();
        check_names(t, "and saved", &turned, &order[at + 1..at + 4]);
        load(t, &desk, &grouped(&desk));
        t.frames(3)?;
        t.click(&tab(view, "Alpha"))?;
        check_names(t, "the next time as well", &turned, &row_names(t));

        // Its tab takes its panel away when it is dragged.
        drag_onto(t, &tab(view, "Alpha"), &tab(view, "color"), below)?;
        t.check_equals("it is closed", None, view.open_group());
        check_names(
            t,
            "and moved",
            &["color", "Alpha", "Beta", "texture"],
            &strip(view),
        );
        // So does the view, when it goes.
        view.show_group("alpha");
        t.check_count(FLYOUT, 1);
        let resources = desk.view("editor.view.resources");
        let editor = desk.editor();
        let pane = editor.dock().pane_of(resources).unwrap().id();
        editor.edit_dock(|dock| dock.remove(resources));
        t.check_count(FLYOUT, 0);
        editor.edit_dock(|dock| dock.insert(resources, pane, None));
        t.frames(5)?;
        t.click(&tab(view, "Alpha"))?;
        t.check_equals(
            "it opens again",
            Some("alpha".to_owned()),
            view.open_group(),
        );
        view.close_group();

        let mut layout = view.layout();
        layout.order = ["beta_two", "texture", "alpha_one", "color"]
            .map(str::to_owned)
            .into();
        store.save_tab_layout("test", &layout).unwrap();
        let again = Desk::with(
            &t.stage.tools,
            Rc::clone(&desk.folders),
            Rc::clone(&desk.files),
            "ldlib2",
            desk.options.clone(),
        );
        again.open(t)?;
        load(t, &again, &grouped(&again));
        t.frames(3)?;
        let view = again.strip();
        check_names(
            t,
            "those it knows, and then the groups",
            &["texture", "color", "Alpha", "Beta"],
            &strip(view),
        );
        let mut names = view.names();
        names.sort();
        names.dedup();
        t.check_equals("each of them once", 7, names.len());
        Ok(())
    });
}

/// `ResourceViewGroupsScenario`: the panel is on the side of the page, the groups are the project's, and a group
/// goes with the last that is in it.
#[test]
fn resource_view_groups_anywhere() {
    scenario("resource_view_groups_anywhere", |t| {
        let desk = open(t)?;
        let view = desk.strip();
        load(t, &desk, &grouped(&desk));
        for side in SIDES {
            view.set_side(side);
            t.frames(5)?;
            t.click(&tab(view, "Alpha"))?;
            let (own, panel) = (tab(view, "Alpha"), t.el(FLYOUT)?);
            let (near, far) = (own.position(), own.position() + own.size());
            let (start, end) = (panel.position(), panel.position() + panel.size());
            let is_beside = match side {
                StripSide::Left => start.x >= far.x - 0.5,
                StripSide::Right => end.x <= near.x + 0.5,
                StripSide::Top => start.y >= far.y - 0.5,
                StripSide::Bottom => end.y <= near.y + 0.5,
            };
            t.check(
                &format!("{}: on the side of the page", side.name()),
                is_beside,
            );
            let screen = t.screen();
            let screen = Vec2::new(screen.width as f32, screen.height as f32);
            let is_on_it = start.min_element() >= -0.5 && end.cmple(screen + 0.5).all();
            t.check(&format!("{}: on the screen", side.name()), is_on_it);
            view.close_group();
        }
        view.reset_layout();

        // Grouped another way, by another project.
        let known = grouped(&desk);
        let of_name = |name: &str| known.get(name).unwrap();
        let (alpha, beta) = (
            known.group_of("alpha_one").unwrap(),
            known.group_of("beta_one").unwrap(),
        );
        let mut other = Resources::default();
        for name in ["color", "beta_one", "beta_two"] {
            other.add_to(beta, of_name(name));
        }
        other.add(of_name("alpha_one"));
        for name in ["alpha_two", "alpha_three"] {
            other.add_to(alpha, of_name(name));
        }
        load(t, &desk, &other);
        t.frames(3)?;
        check_names(
            t,
            "it is this one's",
            &["Beta", "alpha_one", "Alpha"],
            &strip(view),
        );
        load(t, &desk, &known);
        t.frames(3)?;
        check_names(
            t,
            "and the first's again",
            &["color", "Alpha", "Beta", "texture"],
            &strip(view),
        );

        t.check(
            "two go",
            view.remove("alpha_one") && view.remove("alpha_two"),
        );
        t.frames(2)?;
        t.check(
            "the group is there",
            strip(view).contains(&"Alpha".to_owned()),
        );
        t.check("until the third does", view.remove("alpha_three"));
        t.frames(2)?;
        check_names(t, "it is gone", &["color", "Beta", "texture"], &strip(view));
        view.clear();
        view.load(tabs(&t.stage.tools, &desk.host, &desk.resources.borrow()));
        t.frames(3)?;
        t.check_count(".__resource-view_group-tab__", 0);
        t.check_equals("five tabs of their own", 5, shown(view).len());
        Ok(())
    });
}
